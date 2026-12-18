use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, Ordering};

use fls_actors::{
    parse_desired_payload, CmdOutcome, DeviceCmd, ReconcileOutcome, ShadowAgentHost,
};
use embedded_alloc::TlsfHeap as Heap;

const HEAP_BYTES: usize = 16 * 1024;
static mut HEAP_MEM: [u8; HEAP_BYTES] = [0; HEAP_BYTES];
static DEVICE_PHASE: AtomicBool = AtomicBool::new(false);
static DEVICE_HEAP: Heap = Heap::empty();

struct PhasedAlloc;

// SAFETY: Host test setup uses `System`; device phase routes strictly through bounded 16 KiB `DEVICE_HEAP`.
unsafe impl GlobalAlloc for PhasedAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if DEVICE_PHASE.load(Ordering::Acquire) {
            // SAFETY: `DEVICE_HEAP` is initialized once before `DEVICE_PHASE` is enabled.
            unsafe { DEVICE_HEAP.alloc(layout) }
        } else {
            // SAFETY: Forwards host setup allocations to `System`.
            unsafe { System.alloc(layout) }
        }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let base = core::ptr::addr_of!(HEAP_MEM) as usize;
        let addr = ptr as usize;
        if addr >= base && addr < base + HEAP_BYTES {
            // SAFETY: `ptr` lies within `HEAP_MEM` owned by `DEVICE_HEAP`.
            unsafe { DEVICE_HEAP.dealloc(ptr, layout) }
        } else {
            // SAFETY: `ptr` was allocated from `System`.
            unsafe { System.dealloc(ptr, layout) }
        }
    }
}

#[global_allocator]
static ALLOC: PhasedAlloc = PhasedAlloc;

#[test]
fn bounded_16kib_tlsf_heap_handles_shadow_reconcile_and_ring_drain() {
    // SAFETY: Called once before `DEVICE_PHASE` becomes true.
    unsafe {
        DEVICE_HEAP.init(core::ptr::addr_of_mut!(HEAP_MEM) as usize, HEAP_BYTES);
    }

    DEVICE_PHASE.store(true, Ordering::Release);

    let mut host = ShadowAgentHost::new(None, None, 1);
    assert_eq!(host.current_leaf(), "LocalOnly");

    // Buffer 20 offline samples (evicting 4) inside 16 KiB TLSF with zero heap churn.
    for i in 1..=20u32 {
        assert!(host.on_sample(21_000 + (i as i32) * 50, 3_300, i).is_none());
    }
    assert_eq!(host.current_leaf(), "Buffering");
    assert_eq!(host.ring().len(), 16);
    assert_eq!(host.ring().evicted(), 4);

    // Connect and drain all 16 FIFO samples.
    host.on_link_connected();
    assert_eq!(host.current_leaf(), "Draining");
    for expected in 5..=20u32 {
        let item = host.drain_one().expect("fifo drain item");
        assert_eq!(item.seq, expected);
    }
    assert_eq!(host.current_leaf(), "Synced");

    // Reconcile valid + invalid + duplicate retained desired docs + idempotent commands.
    for revn in 1..=10u32 {
        let desired = parse_desired_payload(b"1 24000 1000").unwrap();
        let mut d = desired;
        d.revn = revn;
        d.setpoint_mc = 20_000 + (revn as i32) * 500;
        assert_eq!(host.on_desired(&d), ReconcileOutcome::Applied(revn));
        assert_eq!(host.on_desired(&d), ReconcileOutcome::AlreadyConverged);
        assert_eq!(
            host.on_command(revn as u64, DeviceCmd::Ping),
            CmdOutcome::Applied
        );
        assert_eq!(
            host.on_command(revn as u64, DeviceCmd::Ping),
            CmdOutcome::AlreadyApplied
        );
    }

    let bad = parse_desired_payload(b"11 99999 1000").unwrap();
    assert!(matches!(
        host.on_desired(&bad),
        ReconcileOutcome::Refused { revn: 11, .. }
    ));
    assert_eq!(host.on_desired(&bad), ReconcileOutcome::AlreadyRefused(11));

    drop(host);
    DEVICE_PHASE.store(false, Ordering::Release);
}
