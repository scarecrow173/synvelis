//! ALIB-03 RT 契約証拠: `RtEventQueue::try_emit` と
//! `SuppressingSink::emit`（RT callback が使う queue 投入経路のみ）
//! が heap 割当ても dealloc も行わないことを `assert_no_alloc` の
//! thread-local 測定窓で検証する。`drain` は非 RT 側の消費経路
//! なので計測対象外。
//!
//! `assert_no_alloc` は測定窓を有効化した thread だけに forbid
//! counter を立てる。libtest runtime や他テスト thread の割当ては
//! この測定窓へ混入しない。測定機構自体の TLS 初期化は、実測前の
//! dummy window で測定対象の外へ出す。

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::SystemTime;

use synvelis_library::{
    LibraryEvent, LibraryEventKind, LibraryEventSink, LibraryGeneration, ObservedAt, RtEventQueue,
    SuppressingSink,
};

/// この test binary では、測定窓内の allocation/deallocation が
/// process abort になる。それが契約違反の失敗シグナルである。
#[cfg(debug_assertions)]
#[global_allocator]
static ALLOC: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

fn ev(n: u64) -> LibraryEvent {
    LibraryEvent {
        generation: LibraryGeneration(n),
        kind: LibraryEventKind::CacheCleared,
        at: ObservedAt(SystemTime::UNIX_EPOCH),
    }
}

fn warm_up_measurement_thread() {
    // `assert_no_alloc` 自体が使う thread-local counter と allocator
    // check の初回経路を初期化する。実測対象の RT operation ではなく
    // 測定機構の lazy 初期化を窓の外へ出すため、明示的に許可した
    // 1 回の allocation/deallocation だけを dummy window に含める。
    assert_no_alloc::assert_no_alloc(|| {
        assert_no_alloc::permit_alloc(|| {
            let byte = Box::new(0u8);
            std::hint::black_box(&byte);
            drop(byte);
        });
    });
}

#[test]
fn rt_event_enqueue_is_alloc_and_dealloc_free() {
    warm_up_measurement_thread();

    // 計測対象インスタンス自身を warm-up する。slot ring を満たし、
    // drain して空へ戻すことで、初回アクセス系の遅延初期化を測定窓の
    // 外へ出す。
    let queue = RtEventQueue::new(8);
    for i in 1..=8u64 {
        assert!(queue.try_emit(ev(i)));
    }
    assert_eq!(queue.drain().len(), 8);
    assert!(queue.is_empty());

    // 事前構築した event を事前確保済み slot ring へ move する経路。
    // RT path で heap traffic があれば abort する。
    let events = [ev(1), ev(2), ev(3), ev(4), ev(5), ev(6), ev(7), ev(8)];
    assert_no_alloc::assert_no_alloc(|| {
        for event in events {
            assert!(queue.try_emit(event));
        }
    });
    assert_eq!(queue.len(), 8);
    let _ = queue.drain();

    // SuppressingSink の generation gate を含む合成経路も同じ契約を持つ。
    // stale generation drop branch と queue full drop branch の両方を通す。
    let sink = SuppressingSink::new(RtEventQueue::new(8), LibraryGeneration(0));
    // generation 0 は watermark を進めない warm-up event として 1 slot を
    // 占有する。残り 7 slot に対して generation 1..=7 が入り、
    // generation 8/9 は queue full drop branch を通る。
    sink.emit(ev(0));
    let events = [
        ev(1),
        ev(2),
        ev(3),
        ev(4),
        ev(5),
        ev(6),
        ev(7),
        ev(8),
        ev(3), // watermark 8 より古いので queue へ入る前に drop される
        ev(9),
    ];
    assert_no_alloc::assert_no_alloc(|| {
        for event in events {
            sink.emit(event);
        }
    });
    assert_eq!(sink.latest(), LibraryGeneration(9));
}

#[test]
fn rt_alloc_measurement_excludes_other_threads() {
    warm_up_measurement_thread();

    // helper thread が測定窓の時間内に allocation/deallocation を行っても、
    // その thread には forbid counter がないため測定対象 thread の窓は
    // 失敗しない。Barrier で helper の heap traffic が窓の時間内に入る
    // ことを保証する。
    let start = Arc::new(Barrier::new(2));
    let finish = Arc::new(Barrier::new(2));
    let allocated_bytes = Arc::new(AtomicUsize::new(0));

    let helper = {
        let start = Arc::clone(&start);
        let finish = Arc::clone(&finish);
        let allocated_bytes = Arc::clone(&allocated_bytes);
        thread::spawn(move || {
            start.wait();
            let mut block = Vec::<u8>::with_capacity(4096);
            block.push(1);
            std::hint::black_box(block.as_ptr());
            allocated_bytes.store(block.capacity(), Ordering::Release);
            drop(block);
            finish.wait();
        })
    };

    assert_no_alloc::assert_no_alloc(|| {
        start.wait();
        finish.wait();
    });
    helper.join().unwrap();

    assert!(
        allocated_bytes.load(Ordering::Acquire) >= 4096,
        "helper thread did not record its allocation"
    );
}
