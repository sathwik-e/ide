# AccessKit

This is the shared cross-platform crate for [AccessKit](https://accesskit.dev/). It defines the data structures that represent an accessibility tree, and the trait for handling action requests from assistive technologies.

To use AccessKit in your application or toolkit, you will also need a platform adapter. The following platform adapters are currently available:

* [accesskit_windows](https://crates.io/crates/accesskit_windows): exposes an AccessKit tree on Windows using the UI Automation API
* [accesskit_macos](https://crates.io/crates/accesskit_macos): exposes an AccessKit tree on MacOS through the Cocoa `NSAccessibility` protocol
* [accesskit_unix](https://crates.io/crates/accesskit_unix): exposes an AccessKit tree on Linux and Unix systems through the AT-SPI protocol
* [accesskit_android](https://crates.io/crates/accesskit_android): exposes an AccessKit tree on Android through the Java-based Android accessibility API
* [accesskit_winit](https://crates.io/crates/accesskit_winit): wraps other platform adapters for use with the [winit](https://crates.io/crates/winit) windowing library

Some platform adapters include simple examples.

## QStar integration

This copy of accesskit 0.24.1 uses copy-on-write node properties to share immutable payloads across GPUI snapshots. Its source came from the published crate with SHA-256 `d3b7f7f85a7e5f68090000ed7622545829afd484d210358702ae4cb97dd0c320`. Copyright and licence notices are retained in both source files. [Upstream source and licences](https://github.com/AccessKit/accesskit).
