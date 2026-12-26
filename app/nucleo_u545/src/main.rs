//! Chapter 12: Device Shadows and Offline-First Convergence — Nucleo-U545RE (STM32U545).
//!
//! Runs `ShadowAgentHost` (`smc/shadow.smct`, static `statig`) inside a bounded
//! TLSF heap (16 KiB in default USB mode; 32 KiB shared BSP TLSF heap under `--features wifi`):
//! - Layer 2 `storage_worker` exclusively owns `KvStorage` (`sequential-storage`,
//!   keys `KV_KEY_SHADOW_STATE = 20` and `KV_KEY_SHADOW_REFUSED = 21`) with 16-byte-aligned
//!   STM32U545 NOR flash buffers — never blocking `supervisor_task` or `mqtt_task`
//! - Layer 2 `mqtt_task` registers a real MQTT v5 `WillOptions` LWT
//!   (`{"online":false,"uid":"..."}`, `retain = true`), immediately publishes retained
//!   birth (`{"online":true,"uid":"..."}`), subscribes to `/shadow/desired` + `/cmd`,
//!   and publishes `/shadow/reported`, `/telemetry`, and `/cmd/ack` over either
//!   USB CDC-ACM Port 2 (default) or `edgelink-w61` SPI1 WiFi (`--features wifi`)
//! - Layer 3 `supervisor_task` reconciles shadows, breaks retained bad-revision loops
//!   via persistent `RefusedMemo`, deduplicates commands via `CommandDedupRing<16>`,
//!   buffers offline samples in `OfflineRing<16>` with FIFO drain, and pets `IWDG`
//! - USB CDC-ACM Port 1 `fls2> ` console with 64-byte ZLP framing in default build
//!
//! All pins, clocks, SPI/USB, I2C, flash partitions, UID, and `IWDG` live in
//! `fls-boards`.

#![no_std]
#![no_main]

#[cfg(not(feature = "wifi"))]
use fls_actors::{
    decode_leaf_code, format_cmd_line, format_drain_line, format_reconcile_line,
    format_status_line, parse_cli_cmd, CliCmd, CliParseError, StatusSnapshot,
};
use fls_actors::{
    format_cmd_ack_json, format_telemetry_json, parse_cmd_payload, parse_desired_payload,
    BufferedSample, CmdOutcome, DesiredShadow, DeviceCmd, ReconcileOutcome, RefusedMemo,
    ShadowAction, ShadowAgentHost, ShadowDocument, ShadowStateRecord, ShadowTopics,
    DEFAULT_BATTERY_MV, DEFAULT_CADENCE_MS, DEFAULT_SETPOINT_MC, DEFAULT_TEMP_MC,
    KV_KEY_SHADOW_REFUSED, KV_KEY_SHADOW_STATE, MAX_CADENCE_MS, MIN_CADENCE_MS,
};
use fls_boards::{full as bsp, storage, uid::ChipUid};
use core::num::NonZero;
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU8, Ordering};
use defmt::{info, warn};
use defmt_rtt as _;
use embassy_executor::Spawner;
use embassy_futures::select::{select, select3, Either, Either3};
use embassy_stm32 as _;
use embassy_sync::blocking_mutex::raw::ThreadModeRawMutex;
use embassy_sync::channel::{Channel, Receiver, Sender};
use embassy_sync::signal::Signal;
use embassy_time::{with_timeout, Duration, Instant, Ticker, Timer};
#[cfg(feature = "wifi")]
use embassy_usb as _;
#[cfg(not(feature = "wifi"))]
use embedded_alloc::TlsfHeap as Heap;
use panic_probe as _;
use rust_mqtt::buffer::BumpBuffer;
use rust_mqtt::client::event::{Event as MqttEvent, Publish as MqttPublish};
use rust_mqtt::client::options::{
    ConnectOptions, PublicationOptions, SubscriptionOptions, TopicReference, WillOptions,
};
use rust_mqtt::client::Client;
use rust_mqtt::config::KeepAlive;
use rust_mqtt::types::{MqttBinary, MqttString, TopicFilter, TopicName};
use rust_mqtt::Bytes;
use static_cell::StaticCell;

#[cfg(not(feature = "wifi"))]
const SHADOW_HEAP_BYTES: usize = 16 * 1024;
#[cfg(not(feature = "wifi"))]
static mut SHADOW_HEAP_MEM: [u8; SHADOW_HEAP_BYTES] = [0; SHADOW_HEAP_BYTES];
#[cfg(not(feature = "wifi"))]
#[global_allocator]
static ALLOC: Heap = Heap::empty();

#[cfg(feature = "wifi")]
const WIFI_SSID: &str = match option_env!("FLS_WIFI_SSID") {
    Some(v) => v,
    None => "fls-bench",
};
#[cfg(feature = "wifi")]
const WIFI_PASS: &str = match option_env!("FLS_WIFI_PASS") {
    Some(v) => v,
    None => "fls-bench-pass",
};
#[cfg(feature = "wifi")]
const BROKER_HOST: &str = match option_env!("FLS_BROKER_HOST") {
    Some(v) => v,
    None => "192.168.1.10",
};
#[cfg(feature = "wifi")]
const BROKER_PORT: u16 = 1883;

const SITE_ID: &str = match option_env!("FLS_SITE_ID") {
    Some(v) => v,
    None => "bench",
};
const NODE_CLASS: &str = "nucleo_u545";

const BME280_ADDR: u8 = 0x76;
const BME280_REG_ID: u8 = 0xD0;
const BME280_REG_TEMP_MSB: u8 = 0xFA;

#[repr(align(16))]
struct AlignedKvBuf([u8; 64]);

#[derive(Clone, Copy)]
enum LedOp {
    Set(bool),
    Toggle,
}

#[derive(Clone, Copy)]
struct BootStorageReport {
    state: Option<ShadowStateRecord>,
    refused: Option<RefusedMemo>,
}

#[derive(Clone, Copy)]
enum StorageCmd {
    PersistState(ShadowStateRecord),
    PersistRefused(Option<RefusedMemo>),
}

#[derive(Clone, Copy)]
enum MqttOutbound {
    Birth,
    Reported {
        doc: ShadowDocument,
        refused: Option<RefusedMemo>,
    },
    Telemetry {
        sample: BufferedSample,
        drained: bool,
    },
    CmdAck {
        cmd_id: u64,
        op: DeviceCmd,
        outcome: CmdOutcome,
    },
}

#[derive(Clone, Copy)]
enum AppEvent {
    StorageLoaded(BootStorageReport),
    SampleTick,
    MqttLinkConnected,
    MqttLinkLost,
    #[cfg(not(feature = "wifi"))]
    BenchOnline,
    #[cfg(not(feature = "wifi"))]
    BenchOffline,
    ToggleBenchLink,
    DesiredReceived(DesiredShadow),
    CmdReceived {
        id: u64,
        op: DeviceCmd,
    },
    #[cfg(not(feature = "wifi"))]
    ClearRefused,
}

#[cfg(not(feature = "wifi"))]
#[derive(Clone, Copy)]
enum TapEntry {
    Transition {
        event: &'static str,
        leaf_code: u8,
    },
    Reconcile {
        outcome: ReconcileOutcome,
        doc: ShadowDocument,
    },
    Cmd {
        cmd_id: u64,
        op: DeviceCmd,
        outcome: CmdOutcome,
    },
    Drained {
        sample: BufferedSample,
        remaining: u8,
    },
    Notice(&'static str),
}

type AppTx = Sender<'static, ThreadModeRawMutex, AppEvent, 16>;
type AppRx = Receiver<'static, ThreadModeRawMutex, AppEvent, 16>;
#[cfg(not(feature = "wifi"))]
type TapTx = Sender<'static, ThreadModeRawMutex, TapEntry, 16>;
#[cfg(not(feature = "wifi"))]
type TapRx = Receiver<'static, ThreadModeRawMutex, TapEntry, 16>;
type StorageTx = Sender<'static, ThreadModeRawMutex, StorageCmd, 8>;
type StorageRx = Receiver<'static, ThreadModeRawMutex, StorageCmd, 8>;

// Rule M2/M5: ThreadModeRawMutex — all tasks run on single-core thread-mode executor.
static APP_CELL: StaticCell<Channel<ThreadModeRawMutex, AppEvent, 16>> = StaticCell::new();
#[cfg(not(feature = "wifi"))]
static TAP_CELL: StaticCell<Channel<ThreadModeRawMutex, TapEntry, 16>> = StaticCell::new();
static STORAGE_CELL: StaticCell<Channel<ThreadModeRawMutex, StorageCmd, 8>> = StaticCell::new();
static TOPICS_CELL: StaticCell<ShadowTopics> = StaticCell::new();

static LED_CH: Channel<ThreadModeRawMutex, LedOp, 8> = Channel::new();
static MQTT_OUT_CH: Channel<ThreadModeRawMutex, MqttOutbound, 8> = Channel::new();
static WDT_PROGRESS: Signal<ThreadModeRawMutex, ()> = Signal::new();
static STORAGE_READY: Signal<ThreadModeRawMutex, ()> = Signal::new();

static LIVE_TEMP_MC: AtomicI32 = AtomicI32::new(DEFAULT_TEMP_MC);
static LEAF_CODE: AtomicU8 = AtomicU8::new(1);
static SHADOW_REVN: AtomicU32 = AtomicU32::new(0);
static SETPOINT_MC: AtomicI32 = AtomicI32::new(DEFAULT_SETPOINT_MC);
static CADENCE_MS: AtomicU32 = AtomicU32::new(DEFAULT_CADENCE_MS);
static REFUSED_REVN: AtomicU32 = AtomicU32::new(0);
static RING_DEPTH: AtomicU8 = AtomicU8::new(0);
static RING_EVICTED: AtomicU32 = AtomicU32::new(0);
static CMD_APPLIED: AtomicU32 = AtomicU32::new(0);
static CMD_DEDUP: AtomicU32 = AtomicU32::new(0);
static MQTT_CONNECTED: AtomicBool = AtomicBool::new(false);
static SIM_OFFLINE: AtomicBool = AtomicBool::new(false);

fn sync_atomics(host: &ShadowAgentHost) {
    let doc = host.reported();
    LEAF_CODE.store(host.current_leaf_code(), Ordering::Relaxed);
    SHADOW_REVN.store(doc.revn, Ordering::Relaxed);
    SETPOINT_MC.store(doc.config.setpoint_mc, Ordering::Relaxed);
    CADENCE_MS.store(doc.config.cadence_ms, Ordering::Relaxed);
    REFUSED_REVN.store(host.refused_memo().map_or(0, |m| m.revn), Ordering::Relaxed);
    RING_DEPTH.store(host.ring().len() as u8, Ordering::Relaxed);
    RING_EVICTED.store(host.ring().evicted(), Ordering::Relaxed);
    CMD_APPLIED.store(host.dedup().applied_count(), Ordering::Relaxed);
    CMD_DEDUP.store(host.dedup().dedup_hits(), Ordering::Relaxed);
}

/// Layer 2 dedicated flash storage worker owning `KvStorage`.
///
/// Persists `ShadowStateRecord` (`KV_KEY_SHADOW_STATE = 20`) and `RefusedMemo`
/// (`KV_KEY_SHADOW_REFUSED = 21`) asynchronously with 16-byte-aligned STM32U545
/// buffers so flash latency never stalls `supervisor_task` or `mqtt_task`.
#[embassy_executor::task]
async fn storage_worker(
    kv_flash: storage::KvFlash,
    flash_map: storage::FlashPartitionMap,
    storage_rx: StorageRx,
    app_tx: AppTx,
) {
    flash_map
        .assert_layout()
        .expect("valid nucleo_u545 flash partition map");
    let mut kv_store: storage::KvStorage = storage::make_kv_storage(kv_flash, &flash_map);
    let mut kv_buf = AlignedKvBuf([0u8; 64]);

    let state = kv_store
        .fetch_item::<&[u8]>(&mut kv_buf.0, &KV_KEY_SHADOW_STATE)
        .await
        .ok()
        .flatten()
        .and_then(ShadowStateRecord::decode);

    let refused = kv_store
        .fetch_item::<&[u8]>(&mut kv_buf.0, &KV_KEY_SHADOW_REFUSED)
        .await
        .ok()
        .flatten()
        .and_then(RefusedMemo::decode);

    let _ = app_tx.try_send(AppEvent::StorageLoaded(BootStorageReport {
        state,
        refused,
    }));

    loop {
        match storage_rx.receive().await {
            StorageCmd::PersistState(rec) => {
                let wire = rec.encode();
                let slice: &[u8] = &wire;
                if kv_store
                    .store_item(&mut kv_buf.0, &KV_KEY_SHADOW_STATE, &slice)
                    .await
                    .is_err()
                {
                    warn!("[storage] KV persist shadow state revn={} failed", rec.revn);
                } else {
                    info!("[storage] KV persisted shadow state revn={}", rec.revn);
                }
            }
            StorageCmd::PersistRefused(opt_memo) => {
                let wire = match opt_memo {
                    Some(memo) => memo.encode(),
                    None => [0u8; RefusedMemo::WIRE_LEN],
                };
                let slice: &[u8] = &wire;
                if kv_store
                    .store_item(&mut kv_buf.0, &KV_KEY_SHADOW_REFUSED, &slice)
                    .await
                    .is_err()
                {
                    warn!("[storage] KV persist refused_memo failed");
                } else {
                    info!(
                        "[storage] KV persisted refused_memo={}",
                        opt_memo.map_or(0, |m| m.revn)
                    );
                }
            }
        }
    }
}

fn handle_mqtt_publish(p: &MqttPublish<'_, 0, 1>, topics: &ShadowTopics, app_tx: &AppTx) {
    let Some(topic) = p.topic.name().map(|t| t.as_ref().as_ref()) else {
        return;
    };
    if topic == topics.shadow_desired.as_str() {
        match parse_desired_payload(p.message.as_bytes()) {
            Ok(desired) => {
                let _ = app_tx.try_send(AppEvent::DesiredReceived(desired));
            }
            Err(_) => {
                warn!("[mqtt] ignored malformed /shadow/desired payload");
            }
        }
    } else if topic == topics.cmd.as_str() {
        match parse_cmd_payload(p.message.as_bytes()) {
            Ok((id, op)) => {
                let _ = app_tx.try_send(AppEvent::CmdReceived { id, op });
            }
            Err(_) => {
                warn!("[mqtt] ignored malformed /cmd payload");
            }
        }
    }
}

async fn subscribe_topic<'c, 'b, T>(
    client: &mut Client<'c, 'b, T, BumpBuffer<'b>, 1, 1, 1, 0, 1, 0, 0>,
    filter: &str,
    topics: &ShadowTopics,
    app_tx: &AppTx,
) -> bool
where
    T: embedded_io_async::Read + embedded_io_async::Write,
{
    let Ok(ms) = MqttString::try_from(filter) else {
        return false;
    };
    let tf = TopicFilter::new_unchecked(ms);
    if client
        .subscribe(tf, &SubscriptionOptions::new())
        .await
        .is_err()
    {
        return false;
    }
    loop {
        let step = match client.poll().await {
            Ok(MqttEvent::Suback(_)) => Some(true),
            Ok(MqttEvent::Publish(p)) => {
                handle_mqtt_publish(&p, topics, app_tx);
                None
            }
            Ok(_) => None,
            Err(_) => Some(false),
        };
        // SAFETY: The `MqttEvent` returned by `client.poll()` has been dropped and `Client`
        // stores no references into `BumpBuffer`, so resetting reclaims the arena safely.
        unsafe {
            client.buffer_mut().reset();
        }
        if let Some(done) = step {
            return done;
        }
    }
}

async fn publish_retained_birth<'c, 'b, T>(
    client: &mut Client<'c, 'b, T, BumpBuffer<'b>, 1, 1, 1, 0, 1, 0, 0>,
    topics: &ShadowTopics,
) -> Result<(), ()>
where
    T: embedded_io_async::Read + embedded_io_async::Write,
{
    let tn = TopicName::new_unchecked(MqttString::try_from(topics.lwt.topic()).map_err(|_| ())?);
    let opts = PublicationOptions::new(TopicReference::Name(tn)).retain();
    client
        .publish(&opts, Bytes::from(topics.lwt.online_payload()))
        .await
        .map(|_| ())
        .map_err(|_| ())
}

async fn publish_outbound<'c, 'b, T>(
    client: &mut Client<'c, 'b, T, BumpBuffer<'b>, 1, 1, 1, 0, 1, 0, 0>,
    topics: &ShadowTopics,
    uid_hex: &str,
    msg: MqttOutbound,
) -> Result<(), ()>
where
    T: embedded_io_async::Read + embedded_io_async::Write,
{
    match msg {
        MqttOutbound::Birth => publish_retained_birth(client, topics).await,
        MqttOutbound::Reported { doc, refused } => {
            let mut payload = [0u8; 384];
            let n = doc.format_reported_json_with_refused(refused, &mut payload);
            let tn = TopicName::new_unchecked(
                MqttString::try_from(topics.shadow_reported.as_str()).map_err(|_| ())?,
            );
            let opts = PublicationOptions::new(TopicReference::Name(tn)).retain();
            client
                .publish(&opts, Bytes::from(&payload[..n]))
                .await
                .map(|_| ())
                .map_err(|_| ())
        }
        MqttOutbound::Telemetry { sample, drained } => {
            let mut payload = [0u8; 192];
            let n = format_telemetry_json(uid_hex, &sample, drained, &mut payload);
            let tn = TopicName::new_unchecked(
                MqttString::try_from(topics.telemetry.as_str()).map_err(|_| ())?,
            );
            let opts = PublicationOptions::new(TopicReference::Name(tn));
            client
                .publish(&opts, Bytes::from(&payload[..n]))
                .await
                .map(|_| ())
                .map_err(|_| ())
        }
        MqttOutbound::CmdAck {
            cmd_id,
            op,
            outcome,
        } => {
            let mut payload = [0u8; 160];
            let n = format_cmd_ack_json(uid_hex, cmd_id, op, outcome, &mut payload);
            let tn = TopicName::new_unchecked(
                MqttString::try_from(topics.cmd_ack.as_str()).map_err(|_| ())?,
            );
            let opts = PublicationOptions::new(TopicReference::Name(tn));
            client
                .publish(&opts, Bytes::from(&payload[..n]))
                .await
                .map(|_| ())
                .map_err(|_| ())
        }
    }
}

async fn drive_mqtt_transport<S>(
    stream: S,
    topics: &ShadowTopics,
    uid_hex: &str,
    app_tx: &AppTx,
) -> bool
where
    S: embedded_io_async::Read + embedded_io_async::Write,
{
    let mut bump_storage = [0u8; 2048];
    let mut bump = BumpBuffer::new(&mut bump_storage);
    let mut client = Client::<'_, '_, _, _, 1, 1, 1, 0, 1, 0, 0>::new(&mut bump);

    let keep_alive = KeepAlive::Seconds(NonZero::new(30).expect("non-zero keepalive"));
    let Ok(will_topic_str) = MqttString::try_from(topics.lwt.topic()) else {
        return false;
    };
    let Ok(will_msg) = MqttBinary::from_slice(topics.lwt.offline_payload()) else {
        return false;
    };
    let will = WillOptions::new(TopicName::new_unchecked(will_topic_str), will_msg).retain();
    let conn_opts = ConnectOptions::new()
        .clean_start()
        .keep_alive(keep_alive)
        .will(will);
    let cid = MqttString::try_from(topics.client_id.as_str()).ok();
    if client.connect(stream, &conn_opts, cid).await.is_err() {
        return false;
    }
    // SAFETY: `connect()` has returned and holds no borrowed slices from `BumpBuffer`.
    unsafe {
        client.buffer_mut().reset();
    }

    if publish_retained_birth(&mut client, topics).await.is_err() {
        return false;
    }
    if !subscribe_topic(&mut client, topics.shadow_desired.as_str(), topics, app_tx).await {
        return false;
    }
    if !subscribe_topic(&mut client, topics.cmd.as_str(), topics, app_tx).await {
        return false;
    }

    MQTT_CONNECTED.store(true, Ordering::Release);
    let _ = app_tx.try_send(AppEvent::MqttLinkConnected);
    info!(
        "[mqtt] online with retained LWT+birth {}",
        topics.lwt.topic()
    );

    let mut keepalive = Ticker::every(Duration::from_secs(20));
    loop {
        match select3(
            client.poll_header(),
            MQTT_OUT_CH.receive(),
            keepalive.next(),
        )
        .await
        {
            Either3::First(Ok(hdr)) => {
                let ok = match client.poll_body(hdr).await {
                    Ok(MqttEvent::Publish(p)) => {
                        handle_mqtt_publish(&p, topics, app_tx);
                        true
                    }
                    Ok(_) => true,
                    Err(_) => false,
                };
                // SAFETY: The `MqttEvent` returned by `poll_body()` has been dropped and
                // `Client` stores no references into `BumpBuffer`.
                unsafe {
                    client.buffer_mut().reset();
                }
                if !ok {
                    break;
                }
            }
            Either3::First(Err(_)) => break,
            Either3::Second(out) => {
                if publish_outbound(&mut client, topics, uid_hex, out)
                    .await
                    .is_err()
                {
                    break;
                }
            }
            Either3::Third(()) => {
                if client.ping().await.is_err() {
                    break;
                }
            }
        }
    }

    MQTT_CONNECTED.store(false, Ordering::Release);
    let _ = app_tx.try_send(AppEvent::MqttLinkLost);
    true
}

fn apply_actions(host: &mut ShadowAgentHost, storage_tx: &StorageTx) {
    let actions = host.take_actions();
    for action in actions {
        match action {
            ShadowAction::LedOff => {
                let _ = LED_CH.try_send(LedOp::Set(false));
            }
            ShadowAction::LedOn => {
                let _ = LED_CH.try_send(LedOp::Set(true));
            }
            ShadowAction::LedToggle => {
                let _ = LED_CH.try_send(LedOp::Toggle);
            }
            ShadowAction::PublishBirth => {
                if MQTT_CONNECTED.load(Ordering::Acquire) {
                    let _ = MQTT_OUT_CH.try_send(MqttOutbound::Birth);
                }
            }
            ShadowAction::PublishReported => {
                if MQTT_CONNECTED.load(Ordering::Acquire) {
                    let _ = MQTT_OUT_CH.try_send(MqttOutbound::Reported {
                        doc: *host.reported(),
                        refused: host.refused_memo(),
                    });
                }
            }
            ShadowAction::RecordRefused => {
                let _ = storage_tx.try_send(StorageCmd::PersistRefused(host.refused_memo()));
            }
        }
    }
}

#[embassy_executor::task]
async fn supervisor_task(
    app_rx: AppRx,
    storage_tx: StorageTx,
    #[cfg(not(feature = "wifi"))] tap_tx: TapTx,
) {
    let boot_report = loop {
        match select(app_rx.receive(), Timer::after_secs(1)).await {
            Either::First(AppEvent::StorageLoaded(rep)) => break rep,
            Either::First(_) | Either::Second(()) => {
                WDT_PROGRESS.signal(());
            }
        }
    };

    let mut host = ShadowAgentHost::new(boot_report.state, boot_report.refused, 1);
    apply_actions(&mut host, &storage_tx);
    sync_atomics(&host);
    info!(
        "[sup] shadow ready revn={} refused={}",
        host.reported().revn,
        host.refused_memo().map_or(0, |m| m.revn)
    );
    STORAGE_READY.signal(());
    WDT_PROGRESS.signal(());

    let mut mqtt_live = MQTT_CONNECTED.load(Ordering::Acquire);
    let mut bench_online = false;
    let mut drain_tick = Ticker::every(Duration::from_millis(150));

    loop {
        match select(app_rx.receive(), drain_tick.next()).await {
            Either::First(ev) => {
                #[cfg(not(feature = "wifi"))]
                let prev_leaf = host.current_leaf_code();
                #[cfg(not(feature = "wifi"))]
                let mut ev_label: Option<&'static str> = None;

                match ev {
                    AppEvent::StorageLoaded(_) => {}
                    AppEvent::SampleTick => {
                        let temp_mc = LIVE_TEMP_MC.load(Ordering::Relaxed);
                        let uptime_s = Instant::now().as_secs() as u32;
                        if let Some(sample) = host.on_sample(temp_mc, DEFAULT_BATTERY_MV, uptime_s)
                        {
                            if MQTT_CONNECTED.load(Ordering::Acquire) {
                                let _ = MQTT_OUT_CH.try_send(MqttOutbound::Telemetry {
                                    sample,
                                    drained: false,
                                });
                            }
                        }
                        #[cfg(not(feature = "wifi"))]
                        {
                            ev_label = Some("sample_recorded");
                        }
                    }
                    AppEvent::MqttLinkConnected => {
                        mqtt_live = true;
                        if !SIM_OFFLINE.load(Ordering::Acquire) && !host.is_online() {
                            host.on_link_connected();
                            #[cfg(not(feature = "wifi"))]
                            {
                                ev_label = Some("link_connected");
                            }
                        }
                    }
                    AppEvent::MqttLinkLost => {
                        mqtt_live = false;
                        if !bench_online && host.is_online() {
                            host.on_link_lost();
                            #[cfg(not(feature = "wifi"))]
                            {
                                ev_label = Some("link_lost");
                            }
                        }
                    }
                    #[cfg(not(feature = "wifi"))]
                    AppEvent::BenchOnline => {
                        SIM_OFFLINE.store(false, Ordering::Release);
                        bench_online = !mqtt_live;
                        if !host.is_online() {
                            host.on_link_connected();
                            ev_label = Some("link_connected");
                        } else {
                            let _ = tap_tx.try_send(TapEntry::Notice("already online"));
                        }
                    }
                    #[cfg(not(feature = "wifi"))]
                    AppEvent::BenchOffline => {
                        SIM_OFFLINE.store(true, Ordering::Release);
                        bench_online = false;
                        if host.is_online() {
                            host.on_link_lost();
                            ev_label = Some("link_lost");
                        } else {
                            let _ = tap_tx.try_send(TapEntry::Notice("already offline"));
                        }
                    }
                    AppEvent::ToggleBenchLink => {
                        if host.is_online() {
                            SIM_OFFLINE.store(true, Ordering::Release);
                            bench_online = false;
                            host.on_link_lost();
                            #[cfg(not(feature = "wifi"))]
                            {
                                ev_label = Some("link_lost");
                            }
                        } else {
                            SIM_OFFLINE.store(false, Ordering::Release);
                            bench_online = !mqtt_live;
                            host.on_link_connected();
                            #[cfg(not(feature = "wifi"))]
                            {
                                ev_label = Some("link_connected");
                            }
                        }
                    }
                    AppEvent::DesiredReceived(desired) => {
                        let had_refused = host.refused_memo().is_some();
                        let outcome = host.on_desired(&desired);
                        match outcome {
                            ReconcileOutcome::Applied(_) => {
                                let _ = storage_tx
                                    .try_send(StorageCmd::PersistState(host.to_state_record()));
                                if had_refused && host.refused_memo().is_none() {
                                    let _ = storage_tx.try_send(StorageCmd::PersistRefused(None));
                                }
                            }
                            ReconcileOutcome::Refused { .. } => {
                                if !host.is_online() {
                                    let _ = storage_tx
                                        .try_send(StorageCmd::PersistRefused(host.refused_memo()));
                                }
                            }
                            ReconcileOutcome::AlreadyConverged
                            | ReconcileOutcome::AlreadyRefused(_) => {}
                        }
                        #[cfg(not(feature = "wifi"))]
                        {
                            let _ = tap_tx.try_send(TapEntry::Reconcile {
                                outcome,
                                doc: *host.reported(),
                            });
                            ev_label = Some("desired_received");
                        }
                    }
                    AppEvent::CmdReceived { id, op } => {
                        let outcome = host.on_command(id, op);
                        if MQTT_CONNECTED.load(Ordering::Acquire) {
                            let _ = MQTT_OUT_CH.try_send(MqttOutbound::CmdAck {
                                cmd_id: id,
                                op,
                                outcome,
                            });
                        }
                        #[cfg(not(feature = "wifi"))]
                        let _ = tap_tx.try_send(TapEntry::Cmd {
                            cmd_id: id,
                            op,
                            outcome,
                        });
                    }
                    #[cfg(not(feature = "wifi"))]
                    AppEvent::ClearRefused => {
                        host.clear_refused();
                        let _ = storage_tx.try_send(StorageCmd::PersistRefused(None));
                        let _ = tap_tx.try_send(TapEntry::Notice("cleared refused memo"));
                    }
                }

                apply_actions(&mut host, &storage_tx);
                sync_atomics(&host);
                #[cfg(not(feature = "wifi"))]
                {
                    let next_leaf = host.current_leaf_code();
                    if let Some(event) = ev_label {
                        if next_leaf != prev_leaf {
                            let _ = tap_tx.try_send(TapEntry::Transition {
                                event,
                                leaf_code: next_leaf,
                            });
                        }
                    }
                }
                WDT_PROGRESS.signal(());
            }
            Either::Second(()) => {
                if host.is_online() && !host.ring().is_empty() {
                    #[cfg(not(feature = "wifi"))]
                    let prev_leaf = host.current_leaf_code();
                    if let Some(sample) = host.drain_one() {
                        if MQTT_CONNECTED.load(Ordering::Acquire) {
                            let _ = MQTT_OUT_CH.try_send(MqttOutbound::Telemetry {
                                sample,
                                drained: true,
                            });
                        }
                        #[cfg(not(feature = "wifi"))]
                        let _ = tap_tx.try_send(TapEntry::Drained {
                            sample,
                            remaining: host.ring().len() as u8,
                        });
                        apply_actions(&mut host, &storage_tx);
                        sync_atomics(&host);
                        #[cfg(not(feature = "wifi"))]
                        {
                            let next_leaf = host.current_leaf_code();
                            if next_leaf != prev_leaf {
                                let _ = tap_tx.try_send(TapEntry::Transition {
                                    event: "drain_completed",
                                    leaf_code: next_leaf,
                                });
                            }
                        }
                    }
                }
                WDT_PROGRESS.signal(());
            }
        }
    }
}

#[embassy_executor::task]
async fn sensor_task(mut i2c: bsp::SensorI2c, app_tx: AppTx) {
    Timer::after_millis(100).await;
    let mut id = [0u8; 1];
    let hw_present = matches!(
        with_timeout(
            Duration::from_millis(250),
            i2c.write_read(BME280_ADDR, &[BME280_REG_ID], &mut id),
        )
        .await,
        Ok(Ok(())) if id[0] == 0x60
    );
    info!("[sensor] BME280 probe hw_present={}", hw_present);

    loop {
        let cadence = CADENCE_MS
            .load(Ordering::Relaxed)
            .clamp(MIN_CADENCE_MS, MAX_CADENCE_MS);
        Timer::after_millis(u64::from(cadence)).await;
        if hw_present {
            let mut raw = [0u8; 3];
            match with_timeout(
                Duration::from_millis(250),
                i2c.write_read(BME280_ADDR, &[BME280_REG_TEMP_MSB], &mut raw),
            )
            .await
            {
                Ok(Ok(())) => {
                    let adc =
                        ((raw[0] as i32) << 12) | ((raw[1] as i32) << 4) | ((raw[2] as i32) >> 4);
                    let t_mc = 20_000 + (adc & 0x1FFF);
                    LIVE_TEMP_MC.store(t_mc, Ordering::Relaxed);
                }
                _ => {
                    warn!("[sensor] BME280 read timeout");
                }
            }
        }
        let _ = app_tx.try_send(AppEvent::SampleTick);
    }
}

#[embassy_executor::task]
async fn button_task(mut button: bsp::ButtonInput, app_tx: AppTx) {
    loop {
        button.wait_for_falling_edge().await;
        loop {
            let quiet = Timer::after(Duration::from_millis(20));
            match select(quiet, button.wait_for_any_edge()).await {
                Either::First(_) => break,
                Either::Second(_) => continue,
            }
        }
        if button.is_high() {
            continue;
        }
        match select(
            Timer::after(Duration::from_millis(800)),
            button.wait_for_rising_edge(),
        )
        .await
        {
            Either::First(_) => {
                let _ = app_tx.try_send(AppEvent::ToggleBenchLink);
                button.wait_for_rising_edge().await;
            }
            Either::Second(_) => {
                let _ = app_tx.try_send(AppEvent::SampleTick);
            }
        }
    }
}

#[embassy_executor::task]
async fn led_worker(mut led: bsp::LedOutput) {
    loop {
        match LED_CH.receive().await {
            LedOp::Set(true) => led.set_high(),
            LedOp::Set(false) => led.set_low(),
            LedOp::Toggle => led.toggle(),
        }
    }
}

#[embassy_executor::task]
async fn wdt_task(mut wdt: bsp::WatchdogHandle) {
    loop {
        WDT_PROGRESS.wait().await;
        wdt.pet();
    }
}

#[cfg(not(feature = "wifi"))]
mod usb_bridge {
    use super::*;
    use embassy_usb::class::cdc_acm::{Receiver as CdcRx, Sender as CdcTx};
    use embassy_usb::driver::EndpointError;
    use embassy_usb::UsbDevice;

    struct CdcStream<'a> {
        tx: &'a mut CdcTx<'static, bsp::UsbDrv>,
        rx: &'a mut CdcRx<'static, bsp::UsbDrv>,
        buf: [u8; 64],
        pos: usize,
        len: usize,
    }

    impl<'a> CdcStream<'a> {
        fn new(
            tx: &'a mut CdcTx<'static, bsp::UsbDrv>,
            rx: &'a mut CdcRx<'static, bsp::UsbDrv>,
        ) -> Self {
            Self {
                tx,
                rx,
                buf: [0; 64],
                pos: 0,
                len: 0,
            }
        }
    }

    impl embedded_io_async::ErrorType for CdcStream<'_> {
        type Error = embedded_io_async::ErrorKind;
    }

    impl embedded_io_async::Read for CdcStream<'_> {
        async fn read(&mut self, out: &mut [u8]) -> Result<usize, Self::Error> {
            if out.is_empty() {
                return Ok(0);
            }
            while self.pos >= self.len {
                match self.rx.read_packet(&mut self.buf).await {
                    Ok(0) => continue,
                    Ok(n) => {
                        self.pos = 0;
                        self.len = n;
                    }
                    Err(EndpointError::Disabled) => return Ok(0),
                    Err(_) => return Err(embedded_io_async::ErrorKind::Other),
                }
            }
            let n = out.len().min(self.len - self.pos);
            out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
            self.pos += n;
            Ok(n)
        }
    }

    impl embedded_io_async::Write for CdcStream<'_> {
        async fn write(&mut self, buf: &[u8]) -> Result<usize, Self::Error> {
            if buf.is_empty() {
                return Ok(0);
            }
            let chunk = &buf[..buf.len().min(64)];
            self.tx
                .write_packet(chunk)
                .await
                .map_err(|_| embedded_io_async::ErrorKind::Other)?;
            if chunk.len() == 64 {
                self.tx
                    .write_packet(&[])
                    .await
                    .map_err(|_| embedded_io_async::ErrorKind::Other)?;
            }
            Ok(chunk.len())
        }

        async fn flush(&mut self) -> Result<(), Self::Error> {
            Ok(())
        }
    }

    #[embassy_executor::task]
    pub async fn usb_task(mut dev: UsbDevice<'static, bsp::UsbDrv>) -> ! {
        dev.run().await
    }

    async fn write_cli(tx: &mut CdcTx<'static, bsp::UsbDrv>, msg: &[u8]) {
        for chunk in msg.chunks(64) {
            if tx.write_packet(chunk).await.is_err() {
                return;
            }
        }
        if !msg.is_empty() && msg.len().is_multiple_of(64) {
            let _ = tx.write_packet(&[]).await;
        }
    }

    #[embassy_executor::task]
    pub async fn console_task(
        mut tx: CdcTx<'static, bsp::UsbDrv>,
        mut rx: CdcRx<'static, bsp::UsbDrv>,
        app_tx: AppTx,
        tap_rx: TapRx,
        uid: ChipUid,
    ) {
        let uid_hex = uid.to_hex();
        let mut pkt = [0u8; 64];
        loop {
            tx.wait_connection().await;
            write_cli(
                &mut tx,
                b"\r\nfls-starter [mqtt-shadow] (MQTT Shadow + .smct HSM) (help for commands)\r\nfls2> ",
            )
            .await;
            let mut line = [0u8; 96];
            let mut len = 0usize;

            'session: loop {
                match select(rx.read_packet(&mut pkt), tap_rx.receive()).await {
                    Either::First(Ok(n)) => {
                        for &b in &pkt[..n] {
                            match b {
                                b'\r' | b'\n' => {
                                    write_cli(&mut tx, b"\r\n").await;
                                    let raw = core::str::from_utf8(&line[..len]).unwrap_or("");
                                    match parse_cli_cmd(raw) {
                                        Ok(CliCmd::Help) => {
                                            write_cli(
                                                &mut tx,
                                                b"cmds: status | desired <revn> <sp_mc> <cad_ms> | cmd <id> <ping|reset-ring|bump> | offline | online | sample | clear-refused | reboot\r\n",
                                            )
                                            .await;
                                        }
                                        Ok(CliCmd::Status) => {
                                            let refused_raw = REFUSED_REVN.load(Ordering::Relaxed);
                                            let snap = StatusSnapshot {
                                                leaf: decode_leaf_code(
                                                    LEAF_CODE.load(Ordering::Relaxed),
                                                ),
                                                revn: SHADOW_REVN.load(Ordering::Relaxed),
                                                setpoint_mc: SETPOINT_MC.load(Ordering::Relaxed),
                                                cadence_ms: CADENCE_MS.load(Ordering::Relaxed),
                                                refused_revn: (refused_raw != 0)
                                                    .then_some(refused_raw),
                                                ring_depth: RING_DEPTH.load(Ordering::Relaxed),
                                                ring_evicted: RING_EVICTED.load(Ordering::Relaxed),
                                                cmd_applied: CMD_APPLIED.load(Ordering::Relaxed),
                                                cmd_dedup: CMD_DEDUP.load(Ordering::Relaxed),
                                                mqtt_connected: MQTT_CONNECTED
                                                    .load(Ordering::Acquire),
                                                sim_offline: SIM_OFFLINE.load(Ordering::Acquire),
                                                temp_mc: LIVE_TEMP_MC.load(Ordering::Relaxed),
                                                uid: uid_hex.as_str(),
                                            };
                                            let mut out = [0u8; 320];
                                            let n = format_status_line(&snap, &mut out);
                                            write_cli(&mut tx, &out[..n]).await;
                                        }
                                        Ok(CliCmd::Desired {
                                            revn,
                                            setpoint_mc,
                                            cadence_ms,
                                        }) => {
                                            let _ = app_tx.try_send(AppEvent::DesiredReceived(
                                                DesiredShadow {
                                                    revn,
                                                    setpoint_mc,
                                                    cadence_ms,
                                                    policy_revn: None,
                                                },
                                            ));
                                        }
                                        Ok(CliCmd::Cmd { id, op }) => {
                                            let _ =
                                                app_tx.try_send(AppEvent::CmdReceived { id, op });
                                        }
                                        Ok(CliCmd::Offline) => {
                                            let _ = app_tx.try_send(AppEvent::BenchOffline);
                                        }
                                        Ok(CliCmd::Online) => {
                                            let _ = app_tx.try_send(AppEvent::BenchOnline);
                                        }
                                        Ok(CliCmd::Sample) => {
                                            let _ = app_tx.try_send(AppEvent::SampleTick);
                                        }
                                        Ok(CliCmd::ClearRefused) => {
                                            let _ = app_tx.try_send(AppEvent::ClearRefused);
                                        }
                                        Ok(CliCmd::Reboot) => {
                                            write_cli(&mut tx, b"rebooting...\r\n").await;
                                            Timer::after_millis(50).await;
                                            bsp::system_reset();
                                        }
                                        Err(CliParseError::Empty) => {}
                                        Err(CliParseError::InvalidArg) => {
                                            write_cli(&mut tx, b"invalid argument\r\n").await;
                                        }
                                        Err(CliParseError::Unknown) => {
                                            write_cli(&mut tx, b"unknown cmd\r\n").await;
                                        }
                                    }
                                    len = 0;
                                    write_cli(&mut tx, b"fls2> ").await;
                                }
                                0x08 | 0x7f => len = len.saturating_sub(1),
                                c if c.is_ascii() && len < line.len() => {
                                    line[len] = c;
                                    len += 1;
                                }
                                _ => {}
                            }
                        }
                    }
                    Either::First(Err(_)) => break 'session,
                    Either::Second(tap) => match tap {
                        TapEntry::Transition { event, leaf_code } => {
                            write_cli(&mut tx, b"\r\n[tap fls2] ").await;
                            write_cli(&mut tx, event.as_bytes()).await;
                            write_cli(&mut tx, b" -> ").await;
                            write_cli(&mut tx, decode_leaf_code(leaf_code).as_bytes()).await;
                            write_cli(&mut tx, b"\r\nfls2> ").await;
                        }
                        TapEntry::Reconcile { outcome, doc } => {
                            let mut buf = [0u8; 128];
                            let n = format_reconcile_line(outcome, &doc, &mut buf);
                            write_cli(&mut tx, &buf[..n]).await;
                        }
                        TapEntry::Cmd {
                            cmd_id,
                            op,
                            outcome,
                        } => {
                            let mut buf = [0u8; 112];
                            let n = format_cmd_line(cmd_id, op, outcome, &mut buf);
                            write_cli(&mut tx, &buf[..n]).await;
                        }
                        TapEntry::Drained { sample, remaining } => {
                            let mut buf = [0u8; 112];
                            let n = format_drain_line(&sample, remaining, &mut buf);
                            write_cli(&mut tx, &buf[..n]).await;
                        }
                        TapEntry::Notice(msg) => {
                            write_cli(&mut tx, b"\r\n[fls2] ").await;
                            write_cli(&mut tx, msg.as_bytes()).await;
                            write_cli(&mut tx, b"\r\nfls2> ").await;
                        }
                    },
                }
            }
        }
    }

    #[embassy_executor::task]
    pub async fn mqtt_task(
        mut net_tx_cdc: CdcTx<'static, bsp::UsbDrv>,
        mut net_rx_cdc: CdcRx<'static, bsp::UsbDrv>,
        topics: &'static ShadowTopics,
        uid: ChipUid,
        app_tx: AppTx,
    ) {
        let uid_hex = uid.to_hex();
        STORAGE_READY.wait().await;
        loop {
            net_tx_cdc.wait_connection().await;
            let stream = CdcStream::new(&mut net_tx_cdc, &mut net_rx_cdc);
            let _ = drive_mqtt_transport(stream, topics, uid_hex.as_str(), &app_tx).await;
            Timer::after_secs(2).await;
        }
    }
}

#[cfg(feature = "wifi")]
mod w61_bridge {
    use super::*;
    use w61::at::{AtError, AtLink, Event as W61Event};

    struct W61Socket<'a> {
        at: &'a mut AtLink<bsp::W61Spi>,
        id: u8,
        pending: u32,
        closed: bool,
    }

    impl<'a> W61Socket<'a> {
        fn new(at: &'a mut AtLink<bsp::W61Spi>, id: u8) -> Self {
            Self {
                at,
                id,
                pending: 0,
                closed: false,
            }
        }
    }

    impl embedded_io_async::ErrorType for W61Socket<'_> {
        type Error = embedded_io_async::ErrorKind;
    }

    impl embedded_io_async::Read for W61Socket<'_> {
        async fn read(&mut self, buf: &mut [u8]) -> Result<usize, Self::Error> {
            if buf.is_empty() || self.closed {
                return Ok(0);
            }
            loop {
                loop {
                    match self.at.poll_event() {
                        Some(W61Event::DataAvailable { link, len }) if link == self.id => {
                            self.pending = len;
                            break;
                        }
                        Some(W61Event::SocketClosed { link }) if link == self.id => {
                            self.closed = true;
                            return Ok(0);
                        }
                        Some(_) => {}
                        None => break,
                    }
                }
                if self.pending == 0 {
                    if let Err(AtError::Module) = self.at.poll_idle().await {
                        return Err(embedded_io_async::ErrorKind::Other);
                    }
                    loop {
                        match self.at.poll_event() {
                            Some(W61Event::DataAvailable { link, len }) if link == self.id => {
                                self.pending = len;
                                break;
                            }
                            Some(W61Event::SocketClosed { link }) if link == self.id => {
                                self.closed = true;
                                return Ok(0);
                            }
                            Some(_) => {}
                            None => break,
                        }
                    }
                }
                if self.pending > 0 {
                    let n = self
                        .at
                        .socket_recv(self.id, buf)
                        .await
                        .map_err(|_| embedded_io_async::ErrorKind::Other)?;
                    if n > 0 {
                        self.pending = self.pending.saturating_sub(n as u32);
                        return Ok(n);
                    }
                    self.pending = 0;
                }
                if self.closed {
                    return Ok(0);
                }
                Timer::after_millis(15).await;
            }
        }
    }

    impl embedded_io_async::Write for W61Socket<'_> {
        async fn write(&mut self, buf: &[u8]) -> Result<usize, Self::Error> {
            if buf.is_empty() {
                return Ok(0);
            }
            let chunk = &buf[..buf.len().min(2048)];
            self.at
                .socket_send(self.id, chunk)
                .await
                .map_err(|_| embedded_io_async::ErrorKind::Other)?;
            Ok(chunk.len())
        }

        async fn flush(&mut self) -> Result<(), Self::Error> {
            Ok(())
        }
    }

    #[embassy_executor::task]
    pub async fn mqtt_task(
        mut spi: bsp::W61Spi,
        topics: &'static ShadowTopics,
        uid: ChipUid,
        app_tx: AppTx,
    ) {
        let uid_hex = uid.to_hex();
        STORAGE_READY.wait().await;
        spi.reset_pulse().await;
        let mut at = AtLink::new(spi);

        loop {
            if !at.sync(10).await || at.reset().await.is_err() {
                Timer::after_secs(2).await;
                continue;
            }
            if at.join(WIFI_SSID, WIFI_PASS).await.is_err() {
                Timer::after_secs(3).await;
                continue;
            }
            if at.net_init().await.is_err() {
                Timer::after_secs(2).await;
                continue;
            }
            info!("[w61] joined ssid={}", WIFI_SSID);

            loop {
                if at
                    .socket_connect(0, BROKER_HOST, BROKER_PORT, false, 30)
                    .await
                    .is_err()
                {
                    Timer::after_secs(2).await;
                    break;
                }
                let sock = W61Socket::new(&mut at, 0);
                let _ = drive_mqtt_transport(sock, topics, uid_hex.as_str(), &app_tx).await;
                let _ = at.socket_close(0).await;
                Timer::after_secs(2).await;
            }
        }
    }
}

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    #[cfg(not(feature = "wifi"))]
    // SAFETY: `SHADOW_HEAP_MEM` is dedicated static storage initialized once at boot
    // before any `alloc` type or BSP task runs.
    unsafe {
        ALLOC.init(
            core::ptr::addr_of_mut!(SHADOW_HEAP_MEM) as usize,
            SHADOW_HEAP_BYTES,
        );
    }

    let io = bsp::init();
    let uid_hex = io.chip_uid.to_hex();
    let topics = TOPICS_CELL.init(ShadowTopics::for_uid(SITE_ID, NODE_CLASS, uid_hex.as_str()));

    info!(
        "12-device-shadows nucleo_u545 ready (uid={}, hw_reset={})",
        uid_hex.as_str(),
        io.hw_reset_cause.as_str()
    );

    let app_ch = APP_CELL.init(Channel::new());
    #[cfg(not(feature = "wifi"))]
    let tap_ch = TAP_CELL.init(Channel::new());
    let storage_ch = STORAGE_CELL.init(Channel::new());

    spawner.spawn(
        storage_worker(io.kv, io.flash_map, storage_ch.receiver(), app_ch.sender())
            .expect("spawn storage_worker"),
    );
    spawner.spawn(
        supervisor_task(
            app_ch.receiver(),
            storage_ch.sender(),
            #[cfg(not(feature = "wifi"))]
            tap_ch.sender(),
        )
        .expect("spawn supervisor_task"),
    );
    spawner.spawn(sensor_task(io.i2c, app_ch.sender()).expect("spawn sensor_task"));
    spawner.spawn(button_task(io.button, app_ch.sender()).expect("spawn button_task"));
    spawner.spawn(led_worker(io.led).expect("spawn led_worker"));
    spawner.spawn(wdt_task(io.wdt).expect("spawn wdt_task"));

    #[cfg(not(feature = "wifi"))]
    {
        spawner.spawn(usb_bridge::usb_task(io.usb_dev).expect("spawn usb_task"));
        spawner.spawn(
            usb_bridge::console_task(
                io.cli_tx,
                io.cli_rx,
                app_ch.sender(),
                tap_ch.receiver(),
                io.chip_uid.clone(),
            )
            .expect("spawn console_task"),
        );
        spawner.spawn(
            usb_bridge::mqtt_task(io.net_tx, io.net_rx, topics, io.chip_uid, app_ch.sender())
                .expect("spawn mqtt_task"),
        );
    }

    #[cfg(feature = "wifi")]
    spawner.spawn(
        w61_bridge::mqtt_task(io.w61, topics, io.chip_uid, app_ch.sender())
            .expect("spawn w61 mqtt_task"),
    );
}
