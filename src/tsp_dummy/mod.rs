//! This module provides dummy TSP-related widgets that do nothing.
//!
//! We only need to define dummy widgets for TSP-specific widgets that are used
//! from non-TSP DSL code, i.e., any widgets that exist on the boundary between
//! TSP and non-TSP code.
//!
//! They have the same names as the real widgets in the `tsp` module, and `App::script_mod()`
//! registers them instead of the real ones when the `tsp` feature is not enabled.
//! This allows the rest of the application's DSL to directly use TSP widgets either way.

use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*


    mod.widgets.TspSettingsScreen = View {
        width: Fill, height: 0
        flow: Down
    }

    mod.widgets.CreateWalletModal = View {
        visible: false,
    }

    mod.widgets.CreateDidModal = View {
        visible: false,
    }

    mod.widgets.TspVerifyUser = View {
        visible: false
    }

    mod.widgets.TspVerificationModal = View {
        visible: false
    }

    mod.widgets.TspSignAnycastCheckbox = View {
        visible: false
    }

    mod.widgets.TspSignIndicator = View {
        visible: false
    }
}
