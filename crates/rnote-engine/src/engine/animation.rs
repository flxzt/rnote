// Imports
use tracing::debug;

#[derive(Debug, Clone, Default)]
pub struct Animation {
    frame_in_flight: bool,
    redraw_requested: bool,
}

impl Animation {
    /// Claim an animation frame and request a canvas redraw.
    ///
    /// Returns whether an animation frame was already claimed.
    pub fn claim_frame(&mut self) -> bool {
        self.redraw_requested = true;
        self.claim_frame_silent()
    }

    /// Claim an animation frame without requesting a canvas redraw.
    ///
    /// Returns whether an animation frame was already claimed.
    pub fn claim_frame_silent(&mut self) -> bool {
        if self.frame_in_flight {
            debug!("Animation frame already in flight, skipping");
            true
        } else {
            self.frame_in_flight = true;
            false
        }
    }

    pub fn request_redraw(&mut self) {
        self.redraw_requested = true;
    }

    pub fn take_redraw_request(&mut self) -> bool {
        let requested = self.redraw_requested;
        self.redraw_requested = false;
        requested
    }

    pub fn frame_in_flight(&self) -> bool {
        self.frame_in_flight
    }

    pub fn process_frame(&mut self) -> bool {
        if self.frame_in_flight {
            self.frame_in_flight = false;
            true
        } else {
            false
        }
    }
}
