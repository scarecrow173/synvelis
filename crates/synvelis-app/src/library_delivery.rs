//! Product bookkeeping for one acknowledged Asset Library mount.
//!
//! The composition submits a `ViewSpec` to the renderer; it does not commit
//! the cached projection until this mount accepts the corresponding reply.

use std::cell::Cell;
use std::collections::HashMap;
use std::num::NonZeroU64;
use std::rc::{Rc, Weak};

use ruviform_ui::view::{AttachEpoch, ViewSpec};
use ruviform_ui::{ViewInstanceId, WindowId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stamp {
    pub window: WindowId,
    pub view: ViewInstanceId,
    pub attach_epoch: AttachEpoch,
    pub host_generation: u64,
    pub owner_generation: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Tag {
    stamp: Stamp,
    token: NonZeroU64,
}

#[derive(Default)]
pub(crate) struct Tokens(u64);

impl Tokens {
    pub(crate) fn mint(&mut self) -> Option<NonZeroU64> {
        let next = self.0.checked_add(1)?;
        self.0 = next;
        NonZeroU64::new(next)
    }
}

/// Driver-neutral classification; the composition logs the original error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// Read again on a later shell event, with one bounded attempt.
    Retryable,
    /// An ownership/lifecycle boundary ended this binding.
    Retired,
}

type Outcome = Result<(), Failure>;

#[derive(Clone, Copy)]
struct Completion {
    tag: Tag,
    outcome: Outcome,
}

/// One write-only reply per request. It cannot keep a driver, shell or
/// retired mount alive. Old callbacks may run but cannot touch new work.
pub(crate) struct Reply {
    tag: Tag,
    out: Weak<Cell<Option<Completion>>>,
}

impl Reply {
    pub(crate) fn finish(self, outcome: Outcome) {
        if let Some(out) = self.out.upgrade() {
            out.set(Some(Completion {
                tag: self.tag,
                outcome,
            }));
        }
    }
}

struct Flight {
    tag: Tag,
    work: Work,
    spec: ViewSpec,
    reply: Rc<Cell<Option<Completion>>>,
}

#[derive(Clone, Copy)]
pub(crate) struct Work {
    retry: bool,
    force: bool,
}

impl Work {
    pub(crate) fn force(self) -> bool {
        self.force
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DeliveryPhase {
    Initial,
    Idle,
    Retry,
    Retired,
}

pub(crate) struct MountedLibrary {
    pub stamp: Stamp,
    phase: DeliveryPhase,
    dirty: bool,
    flight: Option<Flight>,
}

impl MountedLibrary {
    pub(crate) fn new(stamp: Stamp) -> Self {
        Self {
            stamp,
            phase: DeliveryPhase::Initial,
            dirty: false,
            flight: None,
        }
    }

    /// Run once after handling lifecycle and Ready attach in a shell event.
    /// A failure observed here can arm a retry but cannot submit it here.
    pub(crate) fn begin_event(
        &mut self,
        event_dirty: bool,
        applied: &mut ViewSpec,
    ) -> Option<Work> {
        if self.phase == DeliveryPhase::Retired {
            return None;
        }
        self.dirty |= event_dirty;
        if let Some(flight) = &self.flight {
            let completion = flight.reply.take()?;
            if completion.tag != flight.tag || completion.tag.stamp != self.stamp {
                return None;
            }
            let flight = self.flight.take()?;
            match completion.outcome {
                Ok(()) => *applied = flight.spec,
                Err(error) => {
                    self.failed(flight.work, error);
                    return None;
                }
            }
        }

        let phase = std::mem::replace(&mut self.phase, DeliveryPhase::Idle);
        let retry = phase == DeliveryPhase::Retry;
        let initial = phase == DeliveryPhase::Initial;
        let dirty = std::mem::take(&mut self.dirty);
        (retry || initial || dirty).then_some(Work {
            retry,
            force: retry || initial,
        })
    }

    /// Begin only after a successful live-model read and, unless forced, a
    /// different spec. Pass the original read's spec and a new session token.
    pub(crate) fn submitted(&mut self, work: Work, token: NonZeroU64, spec: ViewSpec) -> Reply {
        debug_assert!(self.phase != DeliveryPhase::Retired && self.flight.is_none());
        let tag = Tag {
            stamp: self.stamp,
            token,
        };
        let reply = Rc::new(Cell::new(None));
        let out = Rc::downgrade(&reply);
        self.flight = Some(Flight {
            tag,
            work,
            spec,
            reply,
        });
        Reply { tag, out }
    }

    /// A read is part of the same bounded attempt. Token exhaustion passes
    /// a terminal failure, rather than allowing an identifier to wrap.
    pub(crate) fn failed(&mut self, work: Work, error: Failure) {
        match error {
            Failure::Retryable => {
                self.phase = if work.retry {
                    DeliveryPhase::Idle
                } else {
                    DeliveryPhase::Retry
                };
            }
            Failure::Retired => {
                self.dirty = false;
                self.phase = DeliveryPhase::Retired;
            }
        }
    }
}

pub(crate) type Key = (WindowId, ViewInstanceId);

#[derive(Clone, Copy)]
pub(crate) struct Reservation {
    pub window: WindowId,
    pub view: ViewInstanceId,
    pub attach_epoch: AttachEpoch,
    pub host_generation: u64,
}

type Submit = Box<dyn FnMut(Stamp, ViewSpec, Reply)>;

pub(crate) struct LibraryDeliveries {
    reserved: HashMap<Key, Reservation>,
    pub active: HashMap<Key, MountedLibrary>,
    pub tokens: Tokens,
    pub submit: Submit,
}

impl LibraryDeliveries {
    #[cfg(feature = "native")]
    pub(crate) fn new(reservations: impl IntoIterator<Item = Reservation>, submit: Submit) -> Self {
        Self {
            reserved: reservations
                .into_iter()
                .map(|stamp| ((stamp.window, stamp.view), stamp))
                .collect(),
            active: HashMap::new(),
            tokens: Tokens::default(),
            submit,
        }
    }

    #[cfg(feature = "native")]
    pub(crate) fn reserve_runtime(&mut self, reservation: Reservation) {
        self.reserved
            .insert((reservation.window, reservation.view), reservation);
    }

    pub(crate) fn activate(&mut self, key: Key, owner_generation: u32) {
        if let Some(pin) = self.reserved.remove(&key) {
            self.active.insert(
                key,
                MountedLibrary::new(Stamp {
                    window: pin.window,
                    view: pin.view,
                    attach_epoch: pin.attach_epoch,
                    host_generation: pin.host_generation,
                    owner_generation,
                }),
            );
        }
    }

    pub(crate) fn invalidate_view(&mut self, view: ViewInstanceId) {
        // Initial successful attach also reaches this hook, before Ready
        // consumes the boot reservation. Only invalidate live bindings.
        self.active.retain(|(_, instance), _| *instance != view);
    }

    pub(crate) fn retire_window(&mut self, window: WindowId) {
        self.active.retain(|(id, _), _| *id != window);
        self.reserved.retain(|(id, _), _| *id != window);
    }

    pub(crate) fn discard_reservation(&mut self, key: Key) {
        self.reserved.remove(&key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ruviform_ui::view::{A11ySpec, ComponentSpec, ComponentVisualState, PanelSpec};

    fn stamp(n: u64) -> Stamp {
        Stamp {
            window: WindowId::new(n).unwrap(),
            view: ViewInstanceId::new(n).unwrap(),
            attach_epoch: AttachEpoch::new(n),
            host_generation: 1,
            owner_generation: 2,
        }
    }

    fn spec(name: &str) -> ViewSpec {
        ViewSpec {
            root: ComponentSpec::Panel(PanelSpec {
                key: "library".into(),
                title: Some(name.into()),
                children: Vec::new(),
                visual: ComponentVisualState::default(),
                a11y: A11ySpec::default(),
            }),
        }
    }

    fn submit(
        mount: &mut MountedLibrary,
        applied: &mut ViewSpec,
        dirty: bool,
        tokens: &mut Tokens,
        name: &str,
    ) -> Reply {
        let work = mount.begin_event(dirty, applied).unwrap();
        mount.submitted(work, tokens.mint().unwrap(), spec(name))
    }

    #[test]
    fn queued_then_failed_b_before_c_waits_a_distinct_event_and_rereads() {
        let mut tokens = Tokens::default();
        let mut mount = MountedLibrary::new(stamp(1));
        let mut applied = spec("A");
        let b = submit(&mut mount, &mut applied, false, &mut tokens, "B");
        assert!(mount.begin_event(true, &mut applied).is_none());
        assert_eq!(applied, spec("A"));
        b.finish(Err(Failure::Retryable));
        assert!(mount.begin_event(false, &mut applied).is_none());
        assert_eq!(applied, spec("A"));

        let retry = mount.begin_event(false, &mut applied).unwrap();
        assert!(retry.force());
        let c = mount.submitted(retry, tokens.mint().unwrap(), spec("C"));
        assert_eq!(applied, spec("A"));
        c.finish(Ok(()));
        assert!(mount.begin_event(false, &mut applied).is_none());
        assert_eq!(applied, spec("C"));
    }

    #[test]
    fn accepted_inflight_spec_is_truthful_while_later_dirty_remains() {
        let mut tokens = Tokens::default();
        let mut mount = MountedLibrary::new(stamp(1));
        let mut applied = spec("A");
        let b = submit(&mut mount, &mut applied, false, &mut tokens, "B");
        assert!(mount.begin_event(true, &mut applied).is_none());
        b.finish(Ok(()));
        let work = mount.begin_event(false, &mut applied).unwrap();
        assert!(!work.force());
        assert_eq!(applied, spec("B"));
        let c = mount.submitted(work, tokens.mint().unwrap(), spec("C"));
        assert_eq!(applied, spec("B"));
        c.finish(Ok(()));
        assert!(mount.begin_event(false, &mut applied).is_none());
        assert_eq!(applied, spec("C"));
    }

    #[test]
    fn two_failures_stop_automatic_work_until_fresh_dirty() {
        let mut tokens = Tokens::default();
        let mut mount = MountedLibrary::new(stamp(1));
        let mut applied = spec("A");
        let initial = mount.begin_event(false, &mut applied).unwrap();
        assert!(initial.force());
        mount.failed(initial, Failure::Retryable); // First read failed.
        let retry = submit(&mut mount, &mut applied, false, &mut tokens, "B");
        retry.finish(Err(Failure::Retryable)); // Second attempt was rejected.
        for _ in 0..3 {
            assert!(mount.begin_event(false, &mut applied).is_none());
        }
        assert_eq!(applied, spec("A"));
        let work = mount.begin_event(true, &mut applied).unwrap();
        assert!(!work.force());
    }

    #[test]
    fn old_reply_and_malformed_token_cannot_clear_new_request_or_sibling() {
        let mut tokens = Tokens::default();
        let mut old = MountedLibrary::new(stamp(1));
        let mut a_applied = spec("A");
        let mut b_applied = spec("B");
        let late = submit(&mut old, &mut a_applied, false, &mut tokens, "old");
        drop(old); // Lifecycle removes the old mount entirely.
        let mut a = MountedLibrary::new(Stamp {
            owner_generation: 3,
            ..stamp(1)
        });
        let mut b = MountedLibrary::new(stamp(2));
        let a_new = submit(&mut a, &mut a_applied, false, &mut tokens, "A next");
        let b_new = submit(&mut b, &mut b_applied, false, &mut tokens, "B next");
        late.finish(Ok(()));
        // Defense in depth: even a malformed reply in this exact mailbox
        // cannot complete or consume the active in-flight attempt.
        a.flight.as_ref().unwrap().reply.set(Some(Completion {
            tag: b_new.tag,
            outcome: Ok(()),
        }));
        assert!(a.begin_event(false, &mut a_applied).is_none());
        assert!(b.begin_event(false, &mut b_applied).is_none());
        assert_eq!(a_applied, spec("A"));
        assert_eq!(b_applied, spec("B"));
        a_new.finish(Ok(()));
        b_new.finish(Ok(()));
        assert!(a.begin_event(false, &mut a_applied).is_none());
        assert!(b.begin_event(false, &mut b_applied).is_none());
        assert_eq!(a_applied, spec("A next"));
        assert_eq!(b_applied, spec("B next"));
    }

    #[test]
    fn terminal_rejection_and_token_exhaustion_cannot_reactivate() {
        let mut tokens = Tokens::default();
        let mut applied = spec("A");
        let mut mount = MountedLibrary::new(stamp(1));
        let reply = submit(&mut mount, &mut applied, false, &mut tokens, "B");
        reply.finish(Err(Failure::Retired));
        assert!(mount.begin_event(false, &mut applied).is_none());
        assert!(mount.begin_event(true, &mut applied).is_none());
        assert_eq!(applied, spec("A"));
        assert!(Tokens(u64::MAX).mint().is_none());
    }
}
