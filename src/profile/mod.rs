use makepad_widgets::ScriptVm;

pub mod user_devices;
pub mod user_devices_cache;
pub mod user_profile;
pub mod user_profile_cache;
pub mod user_verification_cache;

pub fn script_mod(vm: &mut ScriptVm) {
    user_devices::script_mod(vm);
    user_profile::script_mod(vm);
}
