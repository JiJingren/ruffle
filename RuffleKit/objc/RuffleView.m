/*
 * RuffleView.m - Objective-C wrapper implementation (manual retain/release).
 *
 * Compile with -fno-objc-arc so the framework works on iOS 4/5 as well.
 */

#import "RuffleView.h"

#import <QuartzCore/QuartzCore.h>

@implementation RuffleView {
    RufflePlayerRef _player;
    NSTimer *_timer;
    CFTimeInterval _lastTick;
    BOOL _playing;
    BOOL _autoPaused;
}

+ (Class)layerClass {
    return [CAEAGLLayer class];
}

- (id)initWithFrame:(CGRect)frame {
    self = [super initWithFrame:frame];
    if (self) {
        _supersample = RUFFLE_DEFAULT_SUPERSAMPLE;

        CAEAGLLayer *layer = (CAEAGLLayer *)self.layer;
        layer.opaque = YES;
        layer.contentsScale = [UIScreen mainScreen].scale;
        layer.drawableProperties = [NSDictionary dictionaryWithObjectsAndKeys:
            [NSNumber numberWithBool:NO], kEAGLDrawablePropertyRetainedBacking,
            kEAGLColorFormatRGBA8, kEAGLDrawablePropertyColorFormat,
            nil];

        self.multipleTouchEnabled = NO;

        NSNotificationCenter *center = [NSNotificationCenter defaultCenter];
        [center addObserver:self
                   selector:@selector(applicationWillResignActive:)
                       name:UIApplicationWillResignActiveNotification
                     object:nil];
        [center addObserver:self
                   selector:@selector(applicationDidEnterBackground:)
                       name:UIApplicationDidEnterBackgroundNotification
                     object:nil];
        [center addObserver:self
                   selector:@selector(applicationDidBecomeActive:)
                       name:UIApplicationDidBecomeActiveNotification
                     object:nil];
    }
    return self;
}

- (void)dealloc {
    [[NSNotificationCenter defaultCenter] removeObserver:self];
    [self stopTimer];
    if (_player != NULL) {
        RufflePlayerDestroy(_player);
        _player = NULL;
    }
    [super dealloc];
}

#pragma mark - Loading

- (BOOL)loadSWFData:(NSData *)data {
    if (data == nil || data.length == 0) {
        [self reportError:@"empty SWF data"];
        return NO;
    }

    [self destroyPlayer];

    CGFloat scale = self.contentScaleFactor;
    if (scale <= 0.0) {
        scale = [UIScreen mainScreen].scale;
    }
    if (scale <= 0.0) {
        scale = 1.0;
    }
    CGFloat ss = _supersample >= 1.0 ? _supersample : RUFFLE_DEFAULT_SUPERSAMPLE;
    CGFloat pixelScale = scale * ss;

    uint32_t width = (uint32_t)(CGRectGetWidth(self.bounds) * pixelScale);
    uint32_t height = (uint32_t)(CGRectGetHeight(self.bounds) * pixelScale);

    _player = RufflePlayerCreate((const uint8_t *)data.bytes,
                                 (size_t)data.length,
                                 (void *)self,
                                 width,
                                 height,
                                 (double)pixelScale,
                                 (double)ss);
    if (_player == NULL) {
        [self reportError:@"RufflePlayerCreate failed"];
        return NO;
    }

    _lastTick = CACurrentMediaTime();
    [self startTimer];

    if ([_delegate respondsToSelector:@selector(ruffleViewDidFinishLoading:)]) {
        [_delegate ruffleViewDidFinishLoading:self];
    }
    return YES;
}

- (BOOL)loadSWFFile:(NSString *)path {
    NSData *data = [NSData dataWithContentsOfFile:path];
    if (data == nil) {
        [self reportError:[NSString stringWithFormat:@"cannot read %@", path]];
        return NO;
    }
    return [self loadSWFData:data];
}

#pragma mark - Playback

- (void)play {
    if (_player == NULL) {
        return;
    }
    RuffleAudioResume();
    [self startTimer];
}

- (void)pause {
    [self stopTimer];
    RuffleAudioSuspend();
}

- (void)destroy {
    [self destroyPlayer];
    [[NSNotificationCenter defaultCenter] removeObserver:self];
}

- (void)destroyPlayer {
    [self stopTimer];
    if (_player != NULL) {
        RufflePlayerDestroy(_player);
        _player = NULL;
    }
}

- (BOOL)isPlaying {
    return _playing;
}

#pragma mark - Timer

- (void)startTimer {
    if (_timer != nil) {
        return;
    }
    _lastTick = CACurrentMediaTime();
    _playing = YES;
    _timer = [NSTimer timerWithTimeInterval:1.0 / 60.0
                                     target:self
                                   selector:@selector(tick:)
                                   userInfo:nil
                                    repeats:YES];
    [[NSRunLoop currentRunLoop] addTimer:_timer forMode:NSRunLoopCommonModes];
}

- (void)stopTimer {
    _playing = NO;
    if (_timer != nil) {
        [_timer invalidate];
        _timer = nil;
    }
}

- (void)tick:(NSTimer *)timer {
    if (_player == NULL) {
        return;
    }
    CFTimeInterval now = CACurrentMediaTime();
    double dt = now - _lastTick;
    _lastTick = now;
    RufflePlayerTick(_player, dt);
    if (RufflePlayerNeedsRender(_player)) {
        RufflePlayerRender(_player);
    }
}

#pragma mark - App lifecycle

- (void)applicationWillResignActive:(NSNotification *)notification {
    if (_playing) {
        _autoPaused = YES;
        [self pause];
    }
}

- (void)applicationDidEnterBackground:(NSNotification *)notification {
    if (_playing) {
        _autoPaused = YES;
        [self pause];
    }
}

- (void)applicationDidBecomeActive:(NSNotification *)notification {
    if (_player == NULL) {
        return;
    }
    if (_autoPaused) {
        _autoPaused = NO;
        RuffleAudioResume();
        RufflePlayerResumeSurface(_player);
        [self startTimer];
    }
}

#pragma mark - Touches

- (void)touchesBegan:(NSSet *)touches withEvent:(UIEvent *)event {
    UITouch *touch = [touches anyObject];
    CGPoint point = [touch locationInView:self];
    RuffleMouseDown(_player, (float)point.x, (float)point.y);
}

- (void)touchesMoved:(NSSet *)touches withEvent:(UIEvent *)event {
    UITouch *touch = [touches anyObject];
    CGPoint point = [touch locationInView:self];
    RuffleMouseMove(_player, (float)point.x, (float)point.y);
}

- (void)touchesEnded:(NSSet *)touches withEvent:(UIEvent *)event {
    UITouch *touch = [touches anyObject];
    CGPoint point = [touch locationInView:self];
    RuffleMouseUp(_player, (float)point.x, (float)point.y);
}

- (void)touchesCancelled:(NSSet *)touches withEvent:(UIEvent *)event {
    UITouch *touch = [touches anyObject];
    CGPoint point = [touch locationInView:self];
    RuffleMouseUp(_player, (float)point.x, (float)point.y);
}

#pragma mark - Helpers

- (void)reportError:(NSString *)message {
    if ([_delegate respondsToSelector:@selector(ruffleView:didFailWithError:)]) {
        [_delegate ruffleView:self didFailWithError:message];
    }
}

@end
