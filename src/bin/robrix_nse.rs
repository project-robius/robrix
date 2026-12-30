//! Robrix's notification service extension, which Apple platforms run in a process of its own
//! to show each push from the homeserver.

fn main() {
    // Our Linux and Windows packages build this too without using it, so there it leaves out all of Robrix.
    #[cfg(target_vendor = "apple")]
    robrix::push_extension::run()
}
