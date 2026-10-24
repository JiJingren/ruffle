# Ruffle for iOS

A static framework that embeds the [Ruffle](https://ruffle.rs) Flash Player in an
iOS app. It is built for **iOS 4.0+ on 32-bit devices** (`armv7`, `armv7s`) and
**iOS 7.0+ on 64-bit devices** (`arm64`), plus `i386` / `x86_64` simulator
slices. No Rust toolchain is required to use it.

## Contents

`Ruffle.framework` (static framework):

| File | Description |
| --- | --- |
| `Ruffle` | Fat static library (`armv7`, `armv7s`, `arm64`, `i386`, `x86_64`) |
| `Headers/Ruffle.h` | Pure C API |
| `Headers/RuffleView.h` | Objective-C `UIView` wrapper (optional) |
| `Modules/module.modulemap` | Clang module map (Swift / `@import Ruffle;`) |

## Adding to an Xcode project

1. Copy `Ruffle.framework` into the project and add it to **Frameworks,
   Libraries, and Embedded Content**. Because it is a *static* framework, set
   **Embed** to *Do Not Embed*.
2. Add the system libraries the framework links against:

   - Frameworks: `AudioToolbox`, `AVFoundation`, `CoreFoundation`, `CoreGraphics`,
     `Foundation`, `OpenGLES`, `QuartzCore`, `Security`, `UIKit`
   - Libraries: `libiconv`, `libobjc`, `libSystem`

3. Set the deployment target: iOS 4.0 for 32-bit-only apps, iOS 7.0 if you also
   ship `arm64`.
4. If you use the Objective-C wrapper with ARC enabled, add
   `-fno-objc-arc` to `RuffleView.m` only if you compile the wrapper yourself.
   The prebuilt framework is already compiled with manual retain/release, so no
   flag is needed at the app level.

## Objective-C usage (recommended)

```objc
#import <Ruffle/RuffleView.h>

RuffleView *view = [[RuffleView alloc] initWithFrame:self.view.bounds];
view.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
view.delegate = self;
[self.view addSubview:view];

NSData *swf = [NSData dataWithContentsOfFile:path];
[view loadSWFData:swf];
```

`RuffleView` handles the render timer, touch input, audio, and
background/lock-screen suspension (it pauses on `WillResignActive` /
`DidEnterBackground` and resumes on `DidBecomeActive`). Call `-destroy` before
releasing the view if you want to free the player immediately.

## Pure C API

```c
#import <Ruffle/Ruffle.h>

RuffleSetLogPath("/tmp/ruffle.log");

RufflePlayerRef player = RufflePlayerCreate(swfBytes, swfLen, (void *)glView,
                                            widthPx, heightPx, pixelScale,
                                            RUFFLE_DEFAULT_SUPERSAMPLE);
RufflePlayerTick(player, dt);          // 60 Hz
if (RufflePlayerNeedsRender(player)) {
    RufflePlayerRender(player);
}
RufflePlayerDestroy(player);
```

All calls must be made from the main thread. The `view` passed to
`RufflePlayerCreate` must be a `UIView` whose `+layerClass` is `CAEAGLLayer`.
`widthPx` / `heightPx` are the drawable size in pixels and `pixelScale` is
`contentScaleFactor * supersample` (used to map touch coordinates).

## Building from source

CI (GitHub Actions) builds all five architectures, merges the Objective-C
wrapper into each Rust static library, and publishes `Ruffle.framework.zip` as a
rolling release. See `.github/workflows/build.yml`.
