Static iOS framework embedding the [Ruffle](https://ruffle.rs) Flash Player. No Rust toolchain is required to use it.

Included:
- `Ruffle.framework` — fat static library (`armv7`, `armv7s`, `arm64`, `i386`, `x86_64`)
- `Headers/Ruffle.h` — C API
- `Headers/RuffleView.h` — Objective-C `UIView` wrapper

Targets:
- `armv7-apple-ios` — min iOS 4.0
- `armv7s-apple-ios` — min iOS 4.0
- `aarch64-apple-ios` — min iOS 7.0
- `i386-apple-ios` — min iOS 4.0 (sim)
- `x86_64-apple-ios` — min iOS 7.0 (sim)

Notes:
- Static framework: set **Embed** to *Do Not Embed*
- Link `AudioToolbox`, `AVFoundation`, `CoreFoundation`, `CoreGraphics`, `Foundation`, `OpenGLES`, `QuartzCore`, `Security`, `UIKit`, `libiconv`, `libobjc`, `libSystem`
- Verified on a real jailbroken iPhone 4S (armv7, iOS 6.1.3)

Assets:
- `Ruffle.framework.zip`
