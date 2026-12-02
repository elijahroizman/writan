// What the iPhone and iPad app needs from iOS that the web view can't do itself.
// scripts/ios-project.py adds this file to the app target; it sets itself up when the app loads.
//
// - No bar of arrows and Done above the keyboard. WebKit shows it for any focused field, even
//   with nothing to step between, and it takes a row of the screen.
// - No black behind the keyboard. While the keyboard moves, iOS shows the web view's own
//   background (black by default) wherever the page isn't drawn, so the web view, its scroll view
//   and the window take the page's background colour whenever the keyboard is about to show.

#import <UIKit/UIKit.h>
#import <WebKit/WebKit.h>
#import <objc/runtime.h>

@interface WritanNative : NSObject
@end

@implementation WritanNative

+ (void)load {
  [self removeKeyboardBar];
  NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
  for (NSNotificationName name in @[ UIKeyboardWillShowNotification, UIKeyboardWillChangeFrameNotification,
                                     UIApplicationDidBecomeActiveNotification ]) {
    [center addObserverForName:name object:nil queue:NSOperationQueue.mainQueue usingBlock:^(NSNotification *note) {
      [WritanNative matchBackground];
    }];
  }
}

/// The bar comes from the focused field's inputAccessoryView, which WKContentView provides:
/// answer nil there instead. Only WKContentView changes, not UIResponder for every view.
+ (void)removeKeyboardBar {
  Class content = NSClassFromString(@"WKContentView");
  if (!content) return;
  SEL selector = @selector(inputAccessoryView);
  IMP none = imp_implementationWithBlock(^UIView *(id me) { return nil; });
  if (!class_addMethod(content, selector, none, "@@:")) {
    method_setImplementation(class_getInstanceMethod(content, selector), none);
  }
}

+ (nullable WKWebView *)findWebViewIn:(UIView *)view {
  if ([view isKindOfClass:WKWebView.class]) return (WKWebView *)view;
  for (UIView *child in view.subviews) {
    WKWebView *found = [self findWebViewIn:child];
    if (found) return found;
  }
  return nil;
}

+ (nullable WKWebView *)webView {
  for (UIScene *scene in UIApplication.sharedApplication.connectedScenes) {
    if (![scene isKindOfClass:UIWindowScene.class]) continue;
    for (UIWindow *window in ((UIWindowScene *)scene).windows) {
      WKWebView *found = [self findWebViewIn:window];
      if (found) return found;
    }
  }
  return nil;
}

/// Reads the page's background (the theme's canvas) and paints the native views with it.
+ (void)matchBackground {
  WKWebView *webView = [self webView];
  if (!webView) return;
  NSString *script = @"getComputedStyle(document.body).backgroundColor";
  [webView evaluateJavaScript:script completionHandler:^(id result, NSError *error) {
    if (![result isKindOfClass:NSString.class]) return;
    UIColor *color = [WritanNative colorFromCSS:result];
    if (!color) return;
    webView.backgroundColor = color;
    webView.scrollView.backgroundColor = color;
    if (@available(iOS 15.0, *)) webView.underPageBackgroundColor = color;
    webView.window.backgroundColor = color;
  }];
}

/// "rgb(r, g, b)" or "rgba(r, g, b, a)", as getComputedStyle gives it. Nil when it's see-through.
+ (nullable UIColor *)colorFromCSS:(NSString *)css {
  NSScanner *scanner = [NSScanner scannerWithString:css];
  scanner.charactersToBeSkipped = [NSCharacterSet characterSetWithCharactersInString:@"rgba(), /"];
  double r = 0, g = 0, b = 0, a = 1;
  if (![scanner scanDouble:&r] || ![scanner scanDouble:&g] || ![scanner scanDouble:&b]) return nil;
  [scanner scanDouble:&a];
  if (a < 0.99) return nil;
  return [UIColor colorWithRed:r / 255.0 green:g / 255.0 blue:b / 255.0 alpha:1];
}

@end
