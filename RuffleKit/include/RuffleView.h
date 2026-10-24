/*
 * RuffleView.h - Objective-C convenience wrapper around the Ruffle C API.
 *
 * RuffleView is a UIView backed by a CAEAGLLayer. It owns a player, drives it
 * with a 60 Hz timer, forwards touches as mouse events and automatically
 * pauses/resumes around app backgrounding and the lock screen.
 *
 * The framework is built without ARC; this header is usable from both ARC and
 * MRR callers (the implementation itself is compiled with -fno-objc-arc).
 */

#import <UIKit/UIKit.h>
#import <Foundation/Foundation.h>

#import "Ruffle.h"

@class RuffleView;

@protocol RuffleViewDelegate <NSObject>
@optional
/* Called after a SWF has been loaded and the first frame was rendered. */
- (void)ruffleViewDidFinishLoading:(RuffleView *)view;
/* Called when loading or player creation failed. */
- (void)ruffleView:(RuffleView *)view didFailWithError:(NSString *)message;
@end

@interface RuffleView : UIView

@property (nonatomic, assign) id<RuffleViewDelegate> delegate;

/* Supersampling factor, default RUFFLE_DEFAULT_SUPERSAMPLE (1.25). */
@property (nonatomic, assign) CGFloat supersample;

/* YES while the render timer is running. */
@property (nonatomic, readonly, getter=isPlaying) BOOL playing;

/* Loads a SWF from memory. Returns NO (and notifies the delegate) on failure. */
- (BOOL)loadSWFData:(NSData *)data;

/* Loads a SWF from disk. Returns NO (and notifies the delegate) on failure. */
- (BOOL)loadSWFFile:(NSString *)path;

/* Starts/resumes the render timer and audio. */
- (void)play;

/* Stops the render timer and suspends audio. */
- (void)pause;

/* Destroys the player and stops observing app notifications. */
- (void)destroy;

@end
