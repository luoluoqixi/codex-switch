#import <AppKit/AppKit.h>
#import <AVKit/AVKit.h>
#import <AVFoundation/AVFoundation.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#import <WebKit/WebKit.h>
#include <fcntl.h>
#include <stdbool.h>
#include <stdint.h>
#include <sys/stat.h>

static NSString *const WallpaperScheme = @"codex-wallpaper";
static NSString *const WallpaperRules = @"[{\"trigger\":{\"url-filter\":\"^https?:\"},\"action\":{\"type\":\"block\"}},"
    "{\"trigger\":{\"url-filter\":\"^wss?:\"},\"action\":{\"type\":\"block\"}},"
    "{\"trigger\":{\"url-filter\":\"^file:\"},\"action\":{\"type\":\"block\"}}]";
typedef void (*WallpaperEvent)(void *, bool, const void *, size_t);
typedef void (*WallpaperRelease)(void *);

static BOOL localURL(NSURL *url, NSString *host) {
    return [url.scheme isEqualToString:WallpaperScheme] && [url.host isEqualToString:host]
        && !url.user && !url.password && !url.port;
}

static NSString *resolvedPath(NSString *path) {
    char resolved[PATH_MAX];
    if (!path || !realpath(path.fileSystemRepresentation, resolved)) return nil;
    return [[NSFileManager defaultManager] stringWithFileSystemRepresentation:resolved length:strlen(resolved)];
}

static NSString *assetPath(NSString *root, NSURL *url) {
    NSString *path = url.path;
    if (!root || path.length < 2 || [path containsString:@"\\"]
        || [path lengthOfBytesUsingEncoding:NSUTF8StringEncoding] != strlen(path.UTF8String)) return nil;
    NSString *file = resolvedPath([root stringByAppendingPathComponent:[path substringFromIndex:1]]);
    return [file hasPrefix:[root stringByAppendingString:@"/"]] ? file : nil;
}

static NSString *mimeType(NSString *path) {
    NSString *ext = path.pathExtension.lowercaseString;
    if ([ext isEqualToString:@"js"] || [ext isEqualToString:@"mjs"]) return @"text/javascript";
    if ([ext isEqualToString:@"wasm"]) return @"application/wasm";
    if ([ext isEqualToString:@"pkg"]) return @"application/octet-stream";
    return [UTType typeWithFilenameExtension:ext].preferredMIMEType ?: @"application/octet-stream";
}

static NSData *readAsset(NSURLRequest *request, NSString *root, NSInteger *status,
                         NSMutableDictionary<NSString *, NSString *> *headers) {
    if ([request.HTTPMethod isEqualToString:@"OPTIONS"]) {
        *status = 204;
        return nil;
    }
    BOOL head = [request.HTTPMethod isEqualToString:@"HEAD"];
    if (!head && ![request.HTTPMethod isEqualToString:@"GET"]) {
        *status = 405;
        return nil;
    }
    *status = 404;
    NSString *path = assetPath(root, request.URL);
    if (!path) return nil;
    int fd = open(path.fileSystemRepresentation, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC);
    if (fd < 0) return nil;
    NSFileHandle *file = [[NSFileHandle alloc] initWithFileDescriptor:fd closeOnDealloc:YES];
    struct stat info;
    char opened[PATH_MAX];
    if (fstat(fd, &info) != 0 || !S_ISREG(info.st_mode) || fcntl(fd, F_GETPATH, opened) != 0) return nil;
    NSString *openedPath = [[NSFileManager defaultManager] stringWithFileSystemRepresentation:opened length:strlen(opened)];
    if (![openedPath hasPrefix:[root stringByAppendingString:@"/"]]) return nil;

    long long total = info.st_size;
    long long start = 0, end = total - 1;
    NSString *range = [request valueForHTTPHeaderField:@"Range"];
    *status = 200;
    if (range) {
        NSScanner *scanner = [NSScanner scannerWithString:range];
        scanner.charactersToBeSkipped = nil;
        BOOL prefix = [scanner scanString:@"bytes=" intoString:NULL];
        BOOL suffix = [scanner scanString:@"-" intoString:NULL];
        BOOL hasStart = !suffix && [scanner scanLongLong:&start];
        BOOL dash = suffix || [scanner scanString:@"-" intoString:NULL];
        long long last = 0;
        BOOL hasEnd = [scanner scanLongLong:&last];
        if (hasStart && hasEnd) end = MIN(last, end);
        if (!hasStart && hasEnd) start = total - MIN(last, total);
        if (!prefix || !dash || !scanner.isAtEnd || (!hasStart && !hasEnd)
            || start < 0 || start > end || end >= total || (hasEnd && last < 0)) {
            headers[@"Content-Range"] = [NSString stringWithFormat:@"bytes */%lld", total];
            *status = 416;
            return nil;
        }
        headers[@"Content-Range"] = [NSString stringWithFormat:@"bytes %lld-%lld/%lld", start, end, total];
        *status = 206;
    }
    long long count = end - start + 1;
    if (count > 512LL * 1024 * 1024) {
        *status = 413;
        return nil;
    }
    headers[@"Content-Length"] = [NSString stringWithFormat:@"%lld", count];
    headers[@"Content-Type"] = mimeType(path);
    if (head || count == 0) return nil;
    if (![file seekToOffset:(unsigned long long)start error:NULL]) {
        *status = 500;
        [headers removeObjectForKey:@"Content-Length"];
        return nil;
    }
    NSData *data = [file readDataUpToLength:(NSUInteger)count error:NULL];
    if (data.length != (NSUInteger)count) {
        *status = 500;
        [headers removeObjectForKey:@"Content-Length"];
        return nil;
    }
    return data;
}

@interface CodexWallpaperAssets : NSObject <WKURLSchemeHandler>
@property(nonatomic, copy) NSString *player;
@property(nonatomic, copy) NSString *project;
@property(nonatomic, strong) NSMutableSet<id<WKURLSchemeTask>> *tasks;
@end

@implementation CodexWallpaperAssets
- (void)webView:(WKWebView *)view startURLSchemeTask:(id<WKURLSchemeTask>)task {
    if (self.tasks.count >= 32) {
        [task didFailWithError:[NSError errorWithDomain:NSURLErrorDomain code:NSURLErrorCannotLoadFromNetwork userInfo:nil]];
        return;
    }
    [self.tasks addObject:task];
    NSURLRequest *request = task.request;
    NSURL *url = request.URL;
    NSString *root = localURL(url, @"project") ? self.project : localURL(url, @"player") ? self.player : nil;
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        NSMutableDictionary *headers = [@{
            @"Access-Control-Allow-Origin": @"*",
            @"Access-Control-Allow-Methods": @"GET, HEAD, OPTIONS",
            @"Access-Control-Allow-Headers": @"Range",
            @"Accept-Ranges": @"bytes",
            @"Cache-Control": @"no-store",
            @"Content-Security-Policy": @"default-src codex-wallpaper: data: blob:; "
                "script-src codex-wallpaper: blob: 'unsafe-inline' 'unsafe-eval'; "
                "style-src codex-wallpaper: 'unsafe-inline' data: blob:; "
                "connect-src codex-wallpaper: data: blob:; frame-src codex-wallpaper: blob:; "
                "worker-src codex-wallpaper: blob:; form-action 'none'; object-src 'none'",
        } mutableCopy];
        NSInteger status;
        NSData *data = readAsset(request, root, &status, headers);
        NSHTTPURLResponse *response = [[NSHTTPURLResponse alloc] initWithURL:url statusCode:status
                                                              HTTPVersion:@"HTTP/1.1" headerFields:headers];
        dispatch_async(dispatch_get_main_queue(), ^{
            if (![self.tasks containsObject:task]) return;
            [self.tasks removeObject:task];
            [task didReceiveResponse:response];
            if (data.length) [task didReceiveData:data];
            [task didFinish];
        });
    });
}

- (void)webView:(WKWebView *)view stopURLSchemeTask:(id<WKURLSchemeTask>)task {
    [self.tasks removeObject:task];
}
@end

@interface CodexWallpaperPanel : NSPanel
@end

@implementation CodexWallpaperPanel
- (BOOL)canBecomeKeyWindow { return NO; }
- (BOOL)canBecomeMainWindow { return NO; }
@end

@interface CodexWallpaperView : NSObject <WKNavigationDelegate, WKUIDelegate>
@property(nonatomic, strong) WKWebView *view;
@property(nonatomic, strong) NSPanel *panel;
@property(nonatomic, strong) dispatch_source_t timer;
@property(nonatomic) void *context;
@property(nonatomic) WallpaperEvent event;
@property(nonatomic) WallpaperRelease releaseContext;
@property(nonatomic) BOOL stopped;
@property(nonatomic) BOOL pending;
@property(nonatomic) BOOL paused;
@property(nonatomic) BOOL resuming;
@property(nonatomic) BOOL ready;
@property(nonatomic) double volume;
@property(nonatomic) NSUInteger generation;
@property(nonatomic) NSUInteger failures;
@property(nonatomic) uint32_t captureWidth;
@property(nonatomic) uint32_t captureHeight;
@property(nonatomic) uint32_t captureFPS;
@property(nonatomic) uint8_t jpegQuality;
@end

static NSData *encodeSnapshot(CGImageRef image, size_t width, size_t height, double quality) {
    if (CGImageGetWidth(image) != width || CGImageGetHeight(image) != height) {
        CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        CGContextRef canvas = CGBitmapContextCreate(NULL, width, height, 8, 0, space,
            (CGBitmapInfo)kCGImageAlphaNoneSkipLast);
        CGColorSpaceRelease(space);
        if (!canvas) return nil;
        CGContextSetInterpolationQuality(canvas, kCGInterpolationHigh);
        CGContextDrawImage(canvas, CGRectMake(0, 0, width, height), image);
        image = CGBitmapContextCreateImage(canvas);
        CGContextRelease(canvas);
        if (!image) return nil;
    } else {
        CGImageRetain(image);
    }
    NSBitmapImageRep *bitmap = [[NSBitmapImageRep alloc] initWithCGImage:image];
    CGImageRelease(image);
    // Keep frames bounded without discarding detailed 4K frames or changing their size.
    const NSUInteger limit = 3 * 1024 * 1024;
    for (double factor = quality; factor > 0; factor -= 0.2) {
        NSData *jpeg = [bitmap representationUsingType:NSBitmapImageFileTypeJPEG
            properties:@{NSImageCompressionFactor: @(factor)}];
        if (jpeg.length && jpeg.length <= limit) return jpeg;
    }
    return nil;
}

@implementation CodexWallpaperView
- (void)dealloc {
    if (self.context) self.releaseContext(self.context);
}

- (void)stop {
    self.stopped = YES;
    if (self.timer) dispatch_source_cancel(self.timer);
    self.timer = nil;
    self.view.navigationDelegate = nil;
    self.view.UIDelegate = nil;
    [self.view stopLoading];
    [self.panel orderOut:nil];
    self.panel.contentView = nil;
    self.view = nil;
    self.panel = nil;
}

- (void)fail:(NSString *)message {
    if (self.stopped) return;
    NSData *data = [message dataUsingEncoding:NSUTF8StringEncoding];
    self.event(self.context, false, data.bytes, data.length);
    [self stop];
}

- (void)snapshot {
    NSUInteger generation = self.generation;
    WKSnapshotConfiguration *config = [WKSnapshotConfiguration new];
    // WebKit takes a width in points and returns a backing-scale bitmap.
    config.snapshotWidth = @(self.captureWidth / MAX(1.0, self.panel.backingScaleFactor));
    [self.view takeSnapshotWithConfiguration:config completionHandler:^(NSImage *image, NSError *error) {
        if (self.stopped || self.paused || generation != self.generation) {
            self.pending = NO;
            return;
        }
        CGImageRef cg = [image CGImageForProposedRect:NULL context:nil hints:nil];
        if (!cg) {
            self.pending = NO;
            if (++self.failures >= 8) [self fail:error.localizedDescription ?: @"WKWebView snapshot failed"];
            return;
        }
        CGImageRetain(cg);
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
            NSData *jpeg = encodeSnapshot(cg, self.captureWidth, self.captureHeight, self.jpegQuality / 100.0);
            CGImageRelease(cg);
            dispatch_async(dispatch_get_main_queue(), ^{
                self.pending = NO;
                if (self.stopped || self.paused || generation != self.generation) return;
                if (jpeg.length) {
                    self.failures = 0;
                    self.event(self.context, true, jpeg.bytes, jpeg.length);
                } else if (++self.failures >= 8) {
                    [self fail:@"Could not encode a wallpaper frame within the transport limit"];
                }
            });
        });
    }];
}

- (void)tick {
    if (self.stopped || self.pending || self.paused) return;
    self.pending = YES;
    [self.view evaluateJavaScript:@"globalThis.__codexWallpaperFrame?.(); globalThis.wallpaperStartResult ?? null;"
               completionHandler:^(id value, NSError *error) {
        if (self.stopped || self.paused) {
            self.pending = NO;
            return;
        }
        if (error || ![value isKindOfClass:[NSDictionary class]]) {
            self.pending = NO;
            return;
        }
        NSString *message = value[@"error"];
        if (message) {
            [self fail:[@"WebWallGL: " stringByAppendingString:message]];
        } else if ([value[@"ready"] isEqual:@YES]) {
            self.ready = YES;
            [self snapshot];
        } else {
            self.pending = NO;
        }
    }];
}

- (void)openWithAssets:(CodexWallpaperAssets *)assets url:(NSURL *)url clock:(NSString *)clock {
    // Block network and disk loads in every frame, including imported scripts and styles.
    [[WKContentRuleListStore defaultStore] compileContentRuleListForIdentifier:@"codex-switch-wallpaper-local-v1"
        encodedContentRuleList:WallpaperRules completionHandler:^(WKContentRuleList *list, NSError *error) {
        if (self.stopped) return;
        if (!list) {
            [self fail:error.localizedDescription ?: @"Could not isolate the wallpaper renderer"];
            return;
        }
        WKWebViewConfiguration *config = [WKWebViewConfiguration new];
        config.websiteDataStore = [WKWebsiteDataStore nonPersistentDataStore];
        config.mediaTypesRequiringUserActionForPlayback = WKAudiovisualMediaTypeNone;
        if (@available(macOS 14.0, *)) config.preferences.inactiveSchedulingPolicy = WKInactiveSchedulingPolicyNone;
        [config setURLSchemeHandler:assets forURLScheme:WallpaperScheme];
        [config.userContentController addContentRuleList:list];
        [config.userContentController addUserScript:[[WKUserScript alloc] initWithSource:clock
            injectionTime:WKUserScriptInjectionTimeAtDocumentStart forMainFrameOnly:NO]];
        self.view = [[WKWebView alloc] initWithFrame:NSMakeRect(0, 0, self.captureWidth, self.captureHeight)
                                     configuration:config];
        self.view.navigationDelegate = self;
        self.view.UIDelegate = self;
        // A detached view can run JavaScript but WebKit never starts its media pipeline.
        self.panel = [[CodexWallpaperPanel alloc] initWithContentRect:self.view.frame
            styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel
            backing:NSBackingStoreBuffered defer:NO];
        self.panel.alphaValue = 0;
        self.panel.ignoresMouseEvents = YES;
        self.panel.hidesOnDeactivate = NO;
        self.panel.excludedFromWindowsMenu = YES;
        self.panel.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces
            | NSWindowCollectionBehaviorFullScreenAuxiliary | NSWindowCollectionBehaviorIgnoresCycle;
        self.panel.contentView = self.view;
        [self.panel orderFrontRegardless];
        [self.view loadRequest:[NSURLRequest requestWithURL:url]];
        self.timer = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, dispatch_get_main_queue());
        dispatch_source_set_timer(self.timer, DISPATCH_TIME_NOW, NSEC_PER_SEC / self.captureFPS, NSEC_PER_MSEC * 3);
        __weak CodexWallpaperView *weak = self;
        dispatch_source_set_event_handler(self.timer, ^{ [weak tick]; });
        dispatch_resume(self.timer);
    }];
}

- (void)applyPlayback {
    if (self.stopped || self.paused || self.resuming) return;
    NSString *script = [NSString stringWithFormat:@"globalThis.wallpaperPlayback?.(false, %f);", self.volume];
    [self.view evaluateJavaScript:script completionHandler:nil];
}

- (void)configurePaused:(BOOL)paused volume:(double)volume {
    if (self.stopped) return;
    self.volume = volume;
    if (paused == self.paused) {
        [self applyPlayback];
        return;
    }
    self.paused = paused;
    self.resuming = NO;
    NSUInteger generation = ++self.generation;
    __weak CodexWallpaperView *weak = self;
    if (paused) {
        // Let the engine remember which tracks were playing before WebKit stops them.
        [self.view evaluateJavaScript:@"globalThis.wallpaperPlayback?.(true);" completionHandler:^(__unused id result, __unused NSError *error) {
            CodexWallpaperView *renderer = weak;
            if (renderer.stopped || generation != renderer.generation) return;
            if (@available(macOS 12.0, *)) [renderer.view setAllMediaPlaybackSuspended:YES completionHandler:nil];
        }];
    } else if (@available(macOS 12.0, *)) {
        self.resuming = YES;
        [self.view setAllMediaPlaybackSuspended:NO completionHandler:^{
            CodexWallpaperView *renderer = weak;
            if (generation != renderer.generation) return;
            renderer.resuming = NO;
            [renderer applyPlayback];
        }];
    } else {
        [self applyPlayback];
    }
}

- (void)webView:(WKWebView *)view decidePolicyForNavigationAction:(WKNavigationAction *)action
    decisionHandler:(void (^)(WKNavigationActionPolicy))decision {
    NSURL *url = action.request.URL;
    BOOL allowed = action.targetFrame.isMainFrame
        ? localURL(url, @"player") && [url.path isEqualToString:@"/index.html"]
        : action.targetFrame && (localURL(url, @"project") || [url.absoluteString isEqualToString:@"about:blank"]
            || [url.absoluteString hasPrefix:@"blob:codex-wallpaper://player/"]);
    decision(allowed ? WKNavigationActionPolicyAllow : WKNavigationActionPolicyCancel);
}

- (void)webView:(WKWebView *)view decidePolicyForNavigationResponse:(WKNavigationResponse *)response
    decisionHandler:(void (^)(WKNavigationResponsePolicy))decision {
    decision(response.canShowMIMEType ? WKNavigationResponsePolicyAllow : WKNavigationResponsePolicyCancel);
}

- (void)webView:(WKWebView *)view didFailProvisionalNavigation:(WKNavigation *)navigation withError:(NSError *)error {
    if (!self.ready && error.code != NSURLErrorCancelled) [self fail:error.localizedDescription];
}

- (void)webViewWebContentProcessDidTerminate:(WKWebView *)view {
    [self fail:@"WKWebView wallpaper process exited unexpectedly"];
}

- (void)webView:(WKWebView *)view requestMediaCapturePermissionForOrigin:(WKSecurityOrigin *)origin
    initiatedByFrame:(WKFrameInfo *)frame type:(WKMediaCaptureType)type
    decisionHandler:(void (^)(WKPermissionDecision))decision API_AVAILABLE(macos(12.0)) {
    decision(WKPermissionDecisionDeny);
}
@end

void *codex_wallpaper_open(const char *player, const char *project, const char *url, const char *clock,
    uint32_t width, uint32_t height, uint32_t fps, uint8_t jpegQuality,
    void *context, WallpaperEvent event, WallpaperRelease releaseContext) {
    CodexWallpaperView *renderer = [CodexWallpaperView new];
    renderer.captureWidth = width;
    renderer.captureHeight = height;
    renderer.captureFPS = fps;
    renderer.jpegQuality = jpegQuality;
    renderer.context = context;
    renderer.event = event;
    renderer.releaseContext = releaseContext;
    NSString *playerPath = resolvedPath([NSString stringWithUTF8String:player]);
    NSString *projectPath = resolvedPath([NSString stringWithUTF8String:project]);
    NSURL *navigation = [NSURL URLWithString:[NSString stringWithUTF8String:url]];
    NSString *script = [NSString stringWithUTF8String:clock];
    dispatch_async(dispatch_get_main_queue(), ^{
        if (!playerPath || !projectPath || !navigation || !script) {
            [renderer fail:@"Invalid WKWebView wallpaper path"];
            return;
        }
        CodexWallpaperAssets *assets = [CodexWallpaperAssets new];
        assets.player = playerPath;
        assets.project = projectPath;
        assets.tasks = [NSMutableSet new];
        [renderer openWithAssets:assets url:navigation clock:script];
    });
    return (__bridge_retained void *)renderer;
}

void codex_wallpaper_configure(void *handle, bool paused, double volume) {
    CodexWallpaperView *renderer = (__bridge CodexWallpaperView *)handle;
    dispatch_async(dispatch_get_main_queue(), ^{
        [renderer configurePaused:paused volume:volume];
    });
}

void codex_wallpaper_input(void *handle, const char *events) {
    CodexWallpaperView *renderer = (__bridge CodexWallpaperView *)handle;
    NSString *script = [NSString stringWithFormat:@"globalThis.wallpaperInput?.(%s);", events];
    dispatch_async(dispatch_get_main_queue(), ^{
        if (!renderer.stopped && !renderer.paused) [renderer.view evaluateJavaScript:script completionHandler:nil];
    });
}

void codex_wallpaper_close(void *handle) {
    CodexWallpaperView *renderer = (__bridge_transfer CodexWallpaperView *)handle;
    dispatch_async(dispatch_get_main_queue(), ^{ [renderer stop]; });
}

@interface CodexPreviewWebView : WKWebView
@property(nonatomic) BOOL imagePreview;
@end

@implementation CodexPreviewWebView
- (void)magnifyWithEvent:(NSEvent *)event {
    if (!self.imagePreview) {
        [super magnifyWithEvent:event];
        return;
    }
    NSPoint point = [self convertPoint:event.locationInWindow fromView:nil];
    if (!self.isFlipped) point.y = NSHeight(self.bounds) - point.y;
    [self callAsyncJavaScript:@"window.previewImageMagnify?.(delta, x, y)"
        arguments:@{@"delta": @(event.magnification), @"x": @(point.x), @"y": @(point.y)}
        inFrame:nil inContentWorld:WKContentWorld.pageWorld completionHandler:nil];
}
@end

@interface CodexPreview : NSObject <NSWindowDelegate, WKNavigationDelegate, WKUIDelegate, WKScriptMessageHandler>
@property(nonatomic, strong) NSWindow *window;
@property(nonatomic, strong) WKWebView *web;
@property(nonatomic, strong) AVPlayer *video;
@property(nonatomic, strong) id ended;
@property(nonatomic, strong) id failed;
@property(nonatomic, strong) id escapeMonitor;
@property(nonatomic) BOOL changingFullscreen;
@property(nonatomic, copy) NSString *failure;
@property(nonatomic, copy) NSString *videoFailure;
@property(nonatomic) void *context;
@property(nonatomic) WallpaperRelease closed;
- (void)stop;
@end

@implementation CodexPreview
- (void)showError:(NSString *)message {
    if (!self.window) return;
    NSTextField *label = [NSTextField wrappingLabelWithString:message];
    label.alignment = NSTextAlignmentCenter;
    label.translatesAutoresizingMaskIntoConstraints = NO;
    NSView *body = [NSView new];
    [body addSubview:label];
    [NSLayoutConstraint activateConstraints:@[
        [label.centerYAnchor constraintEqualToAnchor:body.centerYAnchor],
        [label.leadingAnchor constraintEqualToAnchor:body.leadingAnchor constant:24],
        [label.trailingAnchor constraintEqualToAnchor:body.trailingAnchor constant:-24],
    ]];
    self.window.contentView = body;
}

- (void)openVideo:(NSString *)path {
    AVPlayerItem *item = [AVPlayerItem playerItemWithURL:[NSURL fileURLWithPath:path]];
    self.video = [AVPlayer playerWithPlayerItem:item];
    AVPlayerView *view = [[AVPlayerView alloc] initWithFrame:self.window.contentView.bounds];
    view.controlsStyle = AVPlayerViewControlsStyleInline;
    view.player = self.video;
    self.window.contentView = view;
    __weak CodexPreview *weak = self;
    self.ended = [[NSNotificationCenter defaultCenter] addObserverForName:AVPlayerItemDidPlayToEndTimeNotification
        object:item queue:[NSOperationQueue mainQueue] usingBlock:^(__unused NSNotification *notice) {
        AVPlayer *player = weak.video;
        [player seekToTime:kCMTimeZero];
        [player play];
    }];
    self.failed = [[NSNotificationCenter defaultCenter] addObserverForName:AVPlayerItemFailedToPlayToEndTimeNotification
        object:item queue:[NSOperationQueue mainQueue] usingBlock:^(__unused NSNotification *notice) {
        [weak showError:weak.videoFailure];
    }];
    [self.video play];
    // Decode and unsupported-format failures can arrive before playback starts.
    [item addObserver:self forKeyPath:@"status" options:NSKeyValueObservingOptionInitial | NSKeyValueObservingOptionNew context:NULL];
}

- (void)observeValueForKeyPath:(NSString *)keyPath ofObject:(id)object change:(NSDictionary *)change context:(void *)context {
    if ([keyPath isEqualToString:@"status"] && [(AVPlayerItem *)object status] == AVPlayerItemStatusFailed) {
        __weak CodexPreview *weak = self;
        dispatch_async(dispatch_get_main_queue(), ^{ [weak showError:weak.videoFailure]; });
    }
}

- (void)openWeb:(NSString *)player project:(NSString *)project url:(NSURL *)url {
    __weak CodexPreview *weak = self;
    [[WKContentRuleListStore defaultStore] compileContentRuleListForIdentifier:@"codex-switch-wallpaper-local-v1"
        encodedContentRuleList:WallpaperRules completionHandler:^(WKContentRuleList *list, NSError *error) {
        (void)error;
        CodexPreview *preview = weak;
        if (!preview.window) return;
        if (!list || !player || !url) {
            [preview showError:preview.failure];
            return;
        }
        CodexWallpaperAssets *assets = [CodexWallpaperAssets new];
        assets.player = player;
        assets.project = project;
        assets.tasks = [NSMutableSet new];
        WKWebViewConfiguration *config = [WKWebViewConfiguration new];
        config.websiteDataStore = [WKWebsiteDataStore nonPersistentDataStore];
        config.mediaTypesRequiringUserActionForPlayback = WKAudiovisualMediaTypeNone;
        [config setURLSchemeHandler:assets forURLScheme:WallpaperScheme];
        [config.userContentController addContentRuleList:list];
        CodexPreviewWebView *web = [[CodexPreviewWebView alloc]
            initWithFrame:preview.window.contentView.bounds configuration:config];
        for (NSURLQueryItem *item in [NSURLComponents componentsWithURL:url resolvingAgainstBaseURL:NO].queryItems) {
            if ([item.name isEqualToString:@"image"]) web.imagePreview = YES;
        }
        [config.userContentController addScriptMessageHandler:preview name:@"previewFullscreen"];
        preview.web = web;
        preview.web.navigationDelegate = preview;
        preview.web.UIDelegate = preview;
        preview.window.contentView = preview.web;
        preview.escapeMonitor = [NSEvent addLocalMonitorForEventsMatchingMask:NSEventMaskKeyDown handler:^NSEvent *(NSEvent *event) {
            CodexPreview *active = weak;
            if (active.window && event.window == active.window && event.keyCode == 53
                && (active.window.styleMask & NSWindowStyleMaskFullScreen)) {
                if (!active.changingFullscreen) [active.window toggleFullScreen:nil];
                return nil;
            }
            return event;
        }];
        [preview.web loadRequest:[NSURLRequest requestWithURL:url]];
    }];
}

- (void)userContentController:(WKUserContentController *)controller didReceiveScriptMessage:(WKScriptMessage *)message {
    NSURL *url = message.frameInfo.request.URL;
    if (!self.window || self.changingFullscreen || message.webView != self.web
        || !message.frameInfo.isMainFrame || ![message.name isEqualToString:@"previewFullscreen"]
        || !localURL(url, @"player") || ![url.path isEqualToString:@"/preview.html"]
        || ![message.body isKindOfClass:[NSNumber class]]
        || ![self.web.URL.absoluteString isEqualToString:url.absoluteString]) return;
    BOOL fullscreen = (self.window.styleMask & NSWindowStyleMaskFullScreen) != 0;
    if ([message.body boolValue] != fullscreen) [self.window toggleFullScreen:nil];
}

- (void)windowWillEnterFullScreen:(NSNotification *)notification { self.changingFullscreen = YES; }
- (void)windowWillExitFullScreen:(NSNotification *)notification { self.changingFullscreen = YES; }
- (void)syncFullscreen {
    self.changingFullscreen = NO;
    [self.web evaluateJavaScript:(self.window.styleMask & NSWindowStyleMaskFullScreen)
        ? @"window.previewFullscreenChanged?.(true)" : @"window.previewFullscreenChanged?.(false)"
        completionHandler:nil];
}
- (void)windowDidEnterFullScreen:(NSNotification *)notification { [self syncFullscreen]; }
- (void)windowDidExitFullScreen:(NSNotification *)notification { [self syncFullscreen]; }
- (void)windowDidFailToEnterFullScreen:(NSWindow *)window { [self syncFullscreen]; }
- (void)windowDidFailToExitFullScreen:(NSWindow *)window { [self syncFullscreen]; }

- (void)webView:(WKWebView *)view decidePolicyForNavigationAction:(WKNavigationAction *)action
    decisionHandler:(void (^)(WKNavigationActionPolicy))decision {
    NSURL *url = action.request.URL;
    BOOL allowed = action.targetFrame.isMainFrame
        ? localURL(url, @"player") && [url.path isEqualToString:@"/preview.html"]
        : action.targetFrame && (localURL(url, @"project") || [url.absoluteString isEqualToString:@"about:blank"]
            || [url.absoluteString hasPrefix:@"blob:codex-wallpaper://player/"]);
    decision(allowed ? WKNavigationActionPolicyAllow : WKNavigationActionPolicyCancel);
}

- (void)webView:(WKWebView *)view decidePolicyForNavigationResponse:(WKNavigationResponse *)response
    decisionHandler:(void (^)(WKNavigationResponsePolicy))decision {
    decision(response.canShowMIMEType ? WKNavigationResponsePolicyAllow : WKNavigationResponsePolicyCancel);
}

- (void)webView:(WKWebView *)view requestMediaCapturePermissionForOrigin:(WKSecurityOrigin *)origin
    initiatedByFrame:(WKFrameInfo *)frame type:(WKMediaCaptureType)type
    decisionHandler:(void (^)(WKPermissionDecision))decision API_AVAILABLE(macos(12.0)) {
    decision(WKPermissionDecisionDeny);
}

- (void)webView:(WKWebView *)view didFailProvisionalNavigation:(WKNavigation *)navigation withError:(NSError *)error {
    if (error.code != NSURLErrorCancelled) [self showError:self.failure];
}

- (void)webViewWebContentProcessDidTerminate:(WKWebView *)view {
    [self showError:self.failure];
}

- (void)windowWillClose:(NSNotification *)notification { [self stop]; }

- (void)stop {
    if (!self.window) return;
    NSWindow *window = self.window;
    self.window = nil;
    window.delegate = nil;
    window.contentView = nil;
    if (self.escapeMonitor) [NSEvent removeMonitor:self.escapeMonitor];
    self.escapeMonitor = nil;
    [self.web.configuration.userContentController removeScriptMessageHandlerForName:@"previewFullscreen"];
    [self.web stopLoading];
    self.web = nil;
    [self.video pause];
    [self.video.currentItem removeObserver:self forKeyPath:@"status"];
    self.video = nil;
    if (self.ended) [[NSNotificationCenter defaultCenter] removeObserver:self.ended];
    if (self.failed) [[NSNotificationCenter defaultCenter] removeObserver:self.failed];
    self.ended = nil;
    self.failed = nil;
    [window orderOut:nil];
    self.closed(self.context);
}
@end

void *codex_preview_open(const char *title, const char *player, const char *project, const char *url,
    const char *video, const char *failure, const char *videoFailure, void *context, WallpaperRelease closed) {
    CodexPreview *preview = [CodexPreview new];
    preview.context = context;
    preview.closed = closed;
    preview.failure = [NSString stringWithUTF8String:failure];
    preview.videoFailure = [NSString stringWithUTF8String:videoFailure];
    NSRect workArea = NSScreen.mainScreen.visibleFrame;
    NSSize size = NSIsEmptyRect(workArea) ? NSMakeSize(1200, 800)
        : NSMakeSize(workArea.size.width * 0.8, workArea.size.height * 0.8);
    preview.window = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, size.width, size.height)
        styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskClosable | NSWindowStyleMaskResizable | NSWindowStyleMaskMiniaturizable
        backing:NSBackingStoreBuffered defer:NO];
    preview.window.releasedWhenClosed = NO;
    preview.window.collectionBehavior |= NSWindowCollectionBehaviorFullScreenPrimary;
    preview.window.title = [NSString stringWithUTF8String:title];
    preview.window.delegate = preview;
    [preview.window center];
    [preview.window makeKeyAndOrderFront:nil];
    if (video) {
        NSString *path = resolvedPath([NSString stringWithUTF8String:video]);
        if (path) [preview openVideo:path];
        else [preview showError:preview.videoFailure];
    } else {
        [preview openWeb:resolvedPath([NSString stringWithUTF8String:player])
            project:project ? resolvedPath([NSString stringWithUTF8String:project]) : nil
            url:[NSURL URLWithString:[NSString stringWithUTF8String:url]]];
    }
    return (__bridge_retained void *)preview;
}

void codex_preview_close(void *handle) {
    CodexPreview *preview = (__bridge_transfer CodexPreview *)handle;
    [preview stop];
}
