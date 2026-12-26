//! Extended application entry point.
//!
//! Structure: `Board::init` (BSP from `generated_pins.rs`) -> producers ->
//! `BoardActor` (Layer 4 `statig` HSM) -> hardware workers.
//! No code in this file names a pin (Rule L5).

#![no_std]
#![no_main]

use defmt::info;
#[cfg(target_arch = "xtensa")]
use esp_backtrace as _;
#[cfg(target_arch = "xtensa")]
use esp_println as _;

use embassy_executor::Spawner;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::{Channel, Receiver, Sender};
use embassy_time::{Duration, Instant, Ticker, Timer};
use static_cell::StaticCell;

use fls_actors::{action_to_command, AppEvent, BoardActor, WorkerCommand};
use fls_boards::{
    Board, ButtonInput, ConsoleEvent, ConsolePort, LedOutput, BOARD_NAME, BOARD_REV, MCU_FAMILY,
};

#[cfg(feature = "esp32s3")]
use esp_hal as _;

#[cfg(feature = "esp32s3")]
esp_bootloader_esp_idf::esp_app_desc!();

static ACTOR_EVENTS: StaticCell<Channel<CriticalSectionRawMutex, AppEvent, 16>> =
    StaticCell::new();
static LED_CMD: StaticCell<Channel<CriticalSectionRawMutex, WorkerCommand, 8>> = StaticCell::new();

#[embassy_executor::task]
async fn heartbeat_task(events: Sender<'static, CriticalSectionRawMutex, AppEvent, 16>) {
    let mut ticker = Ticker::every(Duration::from_secs(1));
    loop {
        ticker.next().await;
        let _ = events.try_send(AppEvent::Heartbeat);
    }
}

#[embassy_executor::task]
async fn button_task(
    events: Sender<'static, CriticalSectionRawMutex, AppEvent, 16>,
    mut button: ButtonInput,
) {
    loop {
        button.wait_for_falling_edge().await;
        events.send(AppEvent::Button1Pressed).await;
        Timer::after(Duration::from_millis(50)).await;
    }
}

#[embassy_executor::task]
async fn actor_task(
    events: Receiver<'static, CriticalSectionRawMutex, AppEvent, 16>,
    led_tx: Sender<'static, CriticalSectionRawMutex, WorkerCommand, 8>,
) {
    let mut actor = BoardActor::new();
    if let Some(action) = actor.take_initial_action() {
        if let Some(cmd) = action_to_command(action) {
            led_tx.send(cmd).await;
        }
    }

    loop {
        let ev = events.receive().await;
        if let Some(action) = actor.handle(ev) {
            info!("[actor] state -> {} ({})", actor.state_name(), action);
            if let Some(cmd) = action_to_command(action) {
                led_tx.send(cmd).await;
            }
        }
    }
}

#[embassy_executor::task]
async fn led_worker(
    cmd: Receiver<'static, CriticalSectionRawMutex, WorkerCommand, 8>,
    mut led: LedOutput,
) {
    loop {
        match cmd.receive().await {
            WorkerCommand::SetLed1(on) => {
                if on {
                    led.set_high();
                } else {
                    led.set_low();
                }
            }
        }
    }
}

async fn write_boot_status(console: &mut ConsolePort) {
    console.write_all(b"fls-starter [custom-pcb] ").await;
    console.write_all(BOARD_NAME.as_bytes()).await;
    console.write_all(b" (").await;
    console.write_all(BOARD_REV.as_bytes()).await;
    console.write_all(b", ").await;
    console.write_all(MCU_FAMILY.as_bytes()).await;
    console.write_all(b") booted\r\n").await;
}

#[embassy_executor::task]
async fn console_task(mut console: ConsolePort) {
    loop {
        console.wait_connected().await;
        Timer::after(Duration::from_millis(50)).await;
        write_boot_status(&mut console).await;
        let _uptime_secs = Instant::now().as_secs();

        loop {
            match console.wait_activity().await {
                ConsoleEvent::Refresh => write_boot_status(&mut console).await,
                ConsoleEvent::Disconnected => break,
            }
        }
    }
}

#[cfg_attr(feature = "esp32s3", esp_rtos::main)]
#[cfg_attr(not(feature = "esp32s3"), embassy_executor::main)]
async fn main(spawner: Spawner) {
    let peripherals = Board::init(spawner).await;
    info!(
        "fls-starter [custom-pcb] running on {} ({})",
        BOARD_NAME, BOARD_REV
    );

    let actor_events = ACTOR_EVENTS.init(Channel::new());
    let led_cmd = LED_CMD.init(Channel::new());

    spawner.spawn(
        actor_task(actor_events.receiver(), led_cmd.sender()).expect("spawn actor_task"),
    );
    spawner.spawn(heartbeat_task(actor_events.sender()).expect("spawn heartbeat_task"));
    spawner.spawn(
        button_task(actor_events.sender(), peripherals.button).expect("spawn button_task"),
    );
    spawner.spawn(led_worker(led_cmd.receiver(), peripherals.led).expect("spawn led_worker"));
    spawner.spawn(console_task(peripherals.console).expect("spawn console_task"));
}
