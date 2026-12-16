//! GPUI composition for acknowledged Asset Library spec delivery.

use ruviform_ui::view::ViewError;
use ruviform_ui_gpui::{GpuiDriver, ViewMountPin, ViewUpdateError};

use crate::library_delivery::{Failure, LibraryDeliveries, Reply, Reservation, Stamp};
use crate::shell::NativeShell;

impl NativeShell {
    /// Install pinned Asset Library spec delivery for this product session.
    ///
    /// Set before the first Ready event, while composing the same shell for
    /// native and windowed test modes. Record the pins from the actual
    /// `ViewHost`s before moving them into the driver. Other views keep the
    /// legacy enqueue-only path.
    pub fn install_gpui_library_delivery(
        &mut self,
        driver: GpuiDriver,
        pins: impl IntoIterator<Item = ViewMountPin>,
    ) {
        let reservations = pins.into_iter().map(|pin| Reservation {
            window: pin.window,
            view: pin.view,
            attach_epoch: pin.attach_epoch,
            host_generation: pin.generation,
        });
        let submit = Box::new(move |stamp: Stamp, spec, reply: Reply| {
            let pin = ViewMountPin::new(
                stamp.window,
                stamp.view,
                stamp.attach_epoch,
                stamp.host_generation,
            );
            driver.queue_view_update(pin, spec, move |result| {
                reply.finish(result.map_err(|error| {
                    tracing::debug!(
                        window = %pin.window,
                        view = %pin.view,
                        error = %error,
                        "library view update not applied"
                    );
                    classify(&error)
                }));
            });
        });
        self.install_library_delivery(LibraryDeliveries::new(reservations, submit));
    }
}

fn classify(error: &ViewUpdateError) -> Failure {
    match error {
        // A close can still be vetoed; a real destroy retires the binding
        // before the next retry. Invalid input may be superseded by a
        // freshly re-read spec. Neither outcome permits a same-event retry.
        ViewUpdateError::WindowClosing
        | ViewUpdateError::Rejected(
            ViewError::InvalidSpec { .. }
            | ViewError::UnknownComponent { .. }
            | ViewError::InvalidInput { .. },
        ) => Failure::Retryable,
        _ => Failure::Retired,
    }
}
