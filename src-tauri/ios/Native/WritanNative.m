// What the iPhone and iPad app needs from iOS that the web view can't do itself.
// scripts/ios-project.py adds this file to the app target; it sets itself up when the app loads.
//
// - No bar of arrows and Done above the keyboard. WebKit shows it for any focused field, even
//   with nothing to step between, and it takes a row of the screen.
// - No black behind the keyboard. While the keyboard moves, iOS shows the web view's own
//   background (black by default) wherever the page isn't drawn, so the web view, its scroll view
//   and the window take the page's background colour whenever the keyboard is about to show.
// - A bridge the page calls as window.webkit.messageHandlers.writan.postMessage({cmd, ...}), which
//   answers (src/mobile/native.ts): iOS's spell checker (UITextChecker) in English and the
//   phone's languages, and turning the screen to landscape for a presentation.

#import <UIKit/UIKit.h>
#import <WebKit/WebKit.h>
#import <objc/runtime.h>

@interface WritanNative : NSObject <WKScriptMessageHandlerWithReply>
@end

static WritanNative *bridge;
/// The web view the bridge was added to, so it's added once.
static __weak WKWebView *bridged;

@implementation WritanNative

+ (void)load {
  [self removeKeyboardBar];
  bridge = [WritanNative new];
  NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
  for (NSNotificationName name in @[ UIKeyboardWillShowNotification, UIKeyboardWillChangeFrameNotification,
                                     UIApplicationDidBecomeActiveNotification ]) {
    [center addObserverForName:name object:nil queue:NSOperationQueue.mainQueue usingBlock:^(NSNotification *note) {
      [WritanNative attach];
      [WritanNative matchBackground];
    }];
  }
  // The web view appears a moment after launch: look for it until it's there.
  for (NSNumber *delay in @[ @0.3, @1, @2.5, @5 ]) {
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(delay.doubleValue * NSEC_PER_SEC)), dispatch_get_main_queue(), ^{
      [WritanNative attach];
    });
  }
}

/// Adds the bridge to the web view, once.
+ (void)attach {
  WKWebView *webView = [self webView];
  if (!webView || webView == bridged) return;
  bridged = webView;
  [webView.configuration.userContentController addScriptMessageHandlerWithReply:bridge
                                                                   contentWorld:WKContentWorld.pageWorld
                                                                           name:@"writan"];
}

// ── The bridge

- (void)userContentController:(WKUserContentController *)controller
      didReceiveScriptMessage:(WKScriptMessage *)message
                 replyHandler:(void (^)(id _Nullable, NSString *_Nullable))reply {
  NSDictionary *body = [message.body isKindOfClass:NSDictionary.class] ? message.body : @{};
  NSString *cmd = body[@"cmd"];
  if ([cmd isEqualToString:@"ready"]) {
    reply(@YES, nil);
  } else if ([cmd isEqualToString:@"spellCheck"]) {
    reply([WritanNative misspelled:body[@"words"]], nil);
  } else if ([cmd isEqualToString:@"spellSuggest"]) {
    reply([WritanNative suggestionsFor:body[@"word"]], nil);
  } else if ([cmd isEqualToString:@"spellLearn"]) {
    if ([body[@"word"] isKindOfClass:NSString.class]) [UITextChecker learnWord:body[@"word"]];
    reply(@YES, nil);
  } else if ([cmd isEqualToString:@"orientation"]) {
    [WritanNative turnTo:body[@"value"] in:message.webView];
    reply(@YES, nil);
  } else {
    reply(nil, [NSString stringWithFormat:@"Unknown command %@", cmd]);
  }
}

/// The spell checker's languages to use: the phone's preferred ones it has, and English.
+ (NSArray<NSString *> *)languages {
  NSArray<NSString *> *available = UITextChecker.availableLanguages;
  NSMutableArray<NSString *> *out = [NSMutableArray array];
  NSArray<NSString *> *wanted = [NSLocale.preferredLanguages arrayByAddingObject:@"en"];
  for (NSString *preferred in wanted) {
    NSString *code = [preferred stringByReplacingOccurrencesOfString:@"-" withString:@"_"];
    NSString *language = [code componentsSeparatedByString:@"_"].firstObject;
    NSString *match = nil;
    for (NSString *a in available) {
      if ([a caseInsensitiveCompare:code] == NSOrderedSame) { match = a; break; }
    }
    if (!match) {
      for (NSString *a in available) {
        if ([[a componentsSeparatedByString:@"_"].firstObject isEqualToString:language]) { match = a; break; }
      }
    }
    if (match && ![out containsObject:match]) [out addObject:match];
  }
  return out;
}

/// The words misspelled in every language: a Hebrew word isn't wrong because it isn't English.
+ (NSArray<NSString *> *)misspelled:(id)words {
  if (![words isKindOfClass:NSArray.class]) return @[];
  UITextChecker *checker = [UITextChecker new];
  NSArray<NSString *> *languages = [self languages];
  NSMutableArray<NSString *> *out = [NSMutableArray array];
  for (id word in words) {
    if (![word isKindOfClass:NSString.class] || [word length] == 0) continue;
    BOOL right = languages.count == 0;
    for (NSString *language in languages) {
      NSRange wrong = [checker rangeOfMisspelledWordInString:word range:NSMakeRange(0, [word length])
                                                  startingAt:0 wrap:NO language:language];
      if (wrong.location == NSNotFound) { right = YES; break; }
    }
    if (!right) [out addObject:word];
  }
  return out;
}

+ (NSArray<NSString *> *)suggestionsFor:(id)word {
  if (![word isKindOfClass:NSString.class] || [word length] == 0) return @[];
  UITextChecker *checker = [UITextChecker new];
  for (NSString *language in [self languages]) {
    NSArray<NSString *> *guesses = [checker guessesForWordRange:NSMakeRange(0, [word length]) inString:word language:language];
    if (guesses.count) return guesses;
  }
  return @[];
}

/// "landscape" turns an iPhone sideways for a presentation; "auto" lets it follow the phone again.
/// An iPad keeps whatever way it's held.
+ (void)turnTo:(id)value in:(WKWebView *)webView {
  if (UIDevice.currentDevice.userInterfaceIdiom != UIUserInterfaceIdiomPhone) return;
  if (@available(iOS 16.0, *)) {
    UIWindowScene *scene = webView.window.windowScene;
    if (!scene) return;
    BOOL landscape = [value isEqual:@"landscape"];
    UIInterfaceOrientationMask mask = landscape ? UIInterfaceOrientationMaskLandscape : UIInterfaceOrientationMaskAllButUpsideDown;
    UIWindowSceneGeometryPreferencesIOS *preferences = [[UIWindowSceneGeometryPreferencesIOS alloc] initWithInterfaceOrientations:mask];
    [scene requestGeometryUpdateWithPreferences:preferences errorHandler:^(NSError *error) {}];
    [webView.window.rootViewController setNeedsUpdateOfSupportedInterfaceOrientations];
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
