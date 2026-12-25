//! OTA trial-boot profile (`esp-bootloader-esp-idf 0.7` + `esp_hal::flash::Flash` + MWDT + USB-Serial-JTAG)
//! for Waveshare ESP32-S31-Zero.

use ed25519_dalek::{Digest, Sha512, Signature, Verifier, VerifyingKey};
use embassy_time::Duration;
pub use esp_bootloader_esp_idf::ota::OtaImageState;
use esp_bootloader_esp_idf::ota_updater::OtaUpdater;
use esp_bootloader_esp_idf::partitions::PARTITION_TABLE_MAX_LEN;
use esp_hal::clock::CpuClock;
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::peripherals::TIMG0;
use esp_hal::timer::timg::{TimerGroup, Wdt};
use esp_hal::usb::usb_serial_jtag::{
    Config as UsbConfig, UsbSerialJtag, UsbSerialJtagRx, UsbSerialJtagTx,
};

use super::{init_timg0_wdt, DEFAULT_WDT_WINDOW};
pub use super::{read_and_clear_reset_cause, system_reset};
use crate::esp_flash::EspFlashNor;

/// 4 KiB static staging chunk size matching flash erase sectors.
pub const STAGING_BLOCK_BYTES: usize = 4096;

/// Watchdog timeout window (8 s).
pub const WDT_WINDOW: Duration = DEFAULT_WDT_WINDOW;

/// External status LED GPIO output type (`GPIO2`, edge `H2-13`).
pub type LedOutput = Output<'static>;

/// Onboard `BOOT` button GPIO input type (`GPIO61`, active-low with pull-up).
pub type ButtonInput = Input<'static>;

/// ESP32-S31 `TIMG0` Main Watchdog Timer handle.
pub type WatchdogHandle = Wdt<TIMG0<'static>>;

/// Async USB-Serial-JTAG RX stream type (`GPIO34`/`GPIO33`).
pub type ConsoleRx = UsbSerialJtagRx<'static, esp_hal::Async>;

/// Async USB-Serial-JTAG TX stream type (`GPIO34`/`GPIO33`).
pub type ConsoleTx = UsbSerialJtagTx<'static, esp_hal::Async>;

/// ESP-IDF `otadata` + `ota_0`/`ota_1` partition helper owning internal flash.
pub struct OtaFlash {
    flash: EspFlashNor,
}

impl OtaFlash {
    /// Inspect the active OTA partition index and `OtaImageState`.
    pub fn status_summary(&mut self) -> (Option<u8>, Option<OtaImageState>) {
        let mut pt_buf = [0u8; PARTITION_TABLE_MAX_LEN];
        let Ok(mut ota) = OtaUpdater::new(self.flash.as_raw_mut(), &mut pt_buf) else {
            return (None, None);
        };
        let slot = ota.selected_partition().ok().map(|p| p as u8);
        let state = ota.current_ota_state().ok();
        (slot, state)
    }

    /// Stage a synthetic deterministic pattern into the inactive OTA partition.
    pub fn stage_synthetic(
        &mut self,
        total_bytes: u32,
        block: &mut [u8; STAGING_BLOCK_BYTES],
    ) -> Result<u32, &'static str> {
        let mut pt_buf = [0u8; PARTITION_TABLE_MAX_LEN];
        let mut ota = OtaUpdater::new(self.flash.as_raw_mut(), &mut pt_buf)
            .map_err(|_| "no ota partition table")?;
        let (mut region, _next_slot) = ota
            .next_partition()
            .map_err(|_| "inactive ota slot unavailable")?;

        let len = (total_bytes as usize).clamp(4096, 64 * 1024);
        let mut offset = 0usize;
        while offset < len {
            let chunk = (len - offset).min(STAGING_BLOCK_BYTES);
            for (i, b) in block[..chunk].iter_mut().enumerate() {
                *b = ((offset + i) & 0xFF) as u8;
            }
            let sector_end = (offset + chunk).div_ceil(4096) * 4096;
            region
                .erase(offset as u32, sector_end as u32)
                .map_err(|_| "ota slot erase failed")?;
            region
                .write(offset as u32, &block[..chunk])
                .map_err(|_| "ota slot write failed")?;
            offset += chunk;
        }
        Ok(len as u32)
    }

    /// Verify Ed25519 signature over SHA-512 of the staged slot and mark it `New` for trial boot.
    pub fn verify_and_activate(
        &mut self,
        pub_key: &[u8; 32],
        sig_bytes: &[u8; 64],
        len: u32,
        block: &mut [u8; STAGING_BLOCK_BYTES],
    ) -> Result<(), &'static str> {
        let vk = VerifyingKey::from_bytes(pub_key).map_err(|_| "bad verifying key")?;
        let sig = Signature::from_bytes(sig_bytes);

        let mut pt_buf = [0u8; PARTITION_TABLE_MAX_LEN];
        let mut ota = OtaUpdater::new(self.flash.as_raw_mut(), &mut pt_buf)
            .map_err(|_| "no ota partition table")?;
        {
            let (mut region, _next_slot) = ota
                .next_partition()
                .map_err(|_| "inactive ota slot unavailable")?;
            let mut hasher = Sha512::new();
            let mut offset = 0u32;
            while offset < len {
                let n = (len - offset).min(STAGING_BLOCK_BYTES as u32) as usize;
                region
                    .read(offset, &mut block[..n])
                    .map_err(|_| "ota slot read failed")?;
                hasher.update(&block[..n]);
                offset += n as u32;
            }
            let digest = hasher.finalize();
            vk.verify(&digest, &sig)
                .map_err(|_| "ed25519 signature mismatch")?;
        }
        ota.activate_next_partition()
            .map_err(|_| "activate next slot failed")?;
        ota.set_current_ota_state(OtaImageState::New)
            .map_err(|_| "set OtaImageState::New failed")?;
        Ok(())
    }

    /// Commit a `PendingVerify` trial image as `Valid` (returns `true` if committed).
    pub fn mark_booted(&mut self) -> Result<bool, &'static str> {
        let mut pt_buf = [0u8; PARTITION_TABLE_MAX_LEN];
        let mut ota = OtaUpdater::new(self.flash.as_raw_mut(), &mut pt_buf)
            .map_err(|_| "no ota partition table")?;
        if matches!(ota.current_ota_state(), Ok(OtaImageState::PendingVerify)) {
            ota.set_current_ota_state(OtaImageState::Valid)
                .map_err(|_| "mark Valid failed")?;
            Ok(true)
        } else {
            Ok(false)
        }
    }
}

/// Peripherals initialized for OTA trial-boot management on ESP32-S31-Zero.
pub struct OtaIo {
    /// External status LED (`GPIO2`).
    pub led: LedOutput,
    /// Onboard `BOOT` button (`GPIO61`).
    pub button: ButtonInput,
    /// Armed `TIMG0` MWDT watchdog handle.
    pub wdt: WatchdogHandle,
    /// ESP-IDF `otadata` + `ota_0`/`ota_1` flash helper.
    pub ota: OtaFlash,
    /// USB-Serial-JTAG async RX handle.
    pub console_rx: ConsoleRx,
    /// USB-Serial-JTAG async TX handle.
    pub console_tx: ConsoleTx,
    /// Human-readable reset cause captured before arming the watchdog.
    pub reset_cause: &'static str,
}

/// Alias matching chapter `bsp::Io` naming.
pub use OtaIo as Io;

/// Initialize ESP32-S31-Zero `TIMG1` time driver, `TIMG0` MWDT, `OtaFlash`,
/// USB-Serial-JTAG, LED, and `BOOT` button.
pub fn init_ota() -> OtaIo {
    let reset_cause = read_and_clear_reset_cause();
    let config = esp_hal::Config::default().with_cpu_clock(CpuClock::_320MHz);
    let p = esp_hal::init(config);

    let timg1 = TimerGroup::new(p.TIMG1);
    esp_rtos::start(timg1.timer0);

    let wdt = init_timg0_wdt(p.TIMG0);
    let (console_rx, console_tx) =
        UsbSerialJtag::new(p.USB_DEVICE, p.GPIO34, p.GPIO33, UsbConfig::default())
            .expect("init esp32s31 USB Serial/JTAG")
            .into_async()
            .split();

    OtaIo {
        led: Output::new(p.GPIO2, Level::Low, OutputConfig::default()),
        button: Input::new(p.GPIO61, InputConfig::default().with_pull(Pull::Up)),
        wdt,
        ota: OtaFlash {
            flash: EspFlashNor::new(p.FLASH),
        },
        console_rx,
        console_tx,
        reset_cause,
    }
}

/// Alias for [`init_ota`].
pub fn init() -> Io {
    init_ota()
}
