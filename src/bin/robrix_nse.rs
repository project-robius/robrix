//! Robrix's notification service extension, which Apple platforms run in a process of its own
//! to show each push from the homeserver.

fn main() {
    robrix::push_extension::run()
}
