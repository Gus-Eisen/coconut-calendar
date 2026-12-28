#import <UIKit/UIKit.h>
#import <fcntl.h>

// Rust consumes the descriptor and returns only the plain text to display.
extern size_t coconut_invitation_preview(int fd, uint8_t *output, size_t capacity);

@interface CoconutInvitationScene : UIResponder <UIWindowSceneDelegate>
@property(nonatomic, strong) id<UIWindowSceneDelegate> links;
@property(nonatomic, weak) UIWindowScene *scene;
@property(nonatomic, weak) UIAlertController *preview;
@property(nonatomic, copy) NSString *pending;
@property(nonatomic) BOOL reading;
@end

@implementation CoconutInvitationScene

- (void)scene:(UIScene *)scene willConnectToSession:(UISceneSession *)session
    options:(UISceneConnectionOptions *)options {
    self.scene = (UIWindowScene *)scene;
    self.links = [NSClassFromString(@"MaverickSceneDelegate") new];
    [NSNotificationCenter.defaultCenter addObserver:self selector:@selector(windowReady:)
        name:UIWindowDidBecomeKeyNotification object:nil];
    if (options.URLContexts.count) { [self scene:scene openURLContexts:options.URLContexts]; }
    for (NSUserActivity *activity in options.userActivities) {
        [self scene:scene continueUserActivity:activity];
    }
}

- (void)scene:(UIScene *)scene continueUserActivity:(NSUserActivity *)activity {
    [self.links scene:scene continueUserActivity:activity];
}

- (void)scene:(UIScene *)scene openURLContexts:(NSSet<UIOpenURLContext *> *)contexts {
    // Maverick forwards absolute strings. Keep UIKit's original security scope for files.
    UIOpenURLContext *file = nil;
    for (UIOpenURLContext *context in contexts) {
        if (!context.URL.isFileURL) {
            [self.links scene:scene openURLContexts:[NSSet setWithObject:context]];
            continue;
        }
        if (file || self.reading) {
            self.pending = @"Please open one invitation at a time.";
            [self presentPreview];
            return;
        }
        file = context;
    }
    if (!file) { return; }

    NSURL *url = file.URL;
    BOOL inPlace = file.options.openInPlace;
    self.reading = YES;
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        NSString *message = [CoconutInvitationScene readInvitation:url inPlace:inPlace];
        dispatch_async(dispatch_get_main_queue(), ^{
            self.reading = NO;
            self.pending = message;
            [self presentPreview];
        });
    });
}

+ (NSString *)readInvitation:(NSURL *)url inPlace:(BOOL)inPlace {
    if (!url.isFileURL || url.host.length || url.user || url.password || url.port || url.query || url.fragment
        || !url.path.isAbsolutePath || ![url.pathExtension.lowercaseString isEqualToString:@"ics"]) {
        return @"Choose a local .ics file to preview.";
    }

    BOOL scoped = [url startAccessingSecurityScopedResource];
    __block NSString *message = @"Coconut couldn’t read this file. Try opening it again from Files.";
    void (^read)(NSURL *) = ^(NSURL *location) {
        const char *path = location.fileSystemRepresentation;
        if (!path) { return; }
        int fd = open(path, O_RDONLY | O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK);
        if (fd < 0) { return; }

        uint8_t buffer[2048];
        size_t length = coconut_invitation_preview(fd, buffer, sizeof(buffer));
        if (length) {
            NSString *details = [[NSString alloc] initWithBytes:buffer length:length
                encoding:NSUTF8StringEncoding];
            message = [details stringByAppendingString:@"\n\nNo event was added or reply sent."];
        } else {
            message = @"Can’t preview this file. Choose a single, non-repeating invitation up to 64 KB "
                      @"with a start and end time in UTC or a named time zone.";
        }
    };
    if (inPlace || scoped) {
        NSFileCoordinator *coordinator = [[NSFileCoordinator alloc] initWithFilePresenter:nil];
        [coordinator coordinateReadingItemAtURL:url options:NSFileCoordinatorReadingWithoutChanges
            error:nil byAccessor:read];
    } else {
        // UIKit delivered a private copy. Take only the bounded in-memory snapshot.
        read(url);
    }
    if (scoped) { [url stopAccessingSecurityScopedResource]; }
    return message;
}

- (void)sceneDidBecomeActive:(UIScene *)scene {
    dispatch_async(dispatch_get_main_queue(), ^{ [self presentPreview]; });
}

- (void)windowReady:(NSNotification *)notification {
    if (self.pending) { dispatch_async(dispatch_get_main_queue(), ^{ [self presentPreview]; }); }
}

- (void)presentPreview {
    if (!self.pending || self.scene.activationState != UISceneActivationStateForegroundActive) { return; }
    UIViewController *parent = self.scene.keyWindow.rootViewController;
    if (!parent) { return; }
    while (parent.presentedViewController) { parent = parent.presentedViewController; }
    if (parent == self.preview) {
        self.preview.message = self.pending;
    } else {
        UIAlertController *alert = [UIAlertController alertControllerWithTitle:@"Invitation preview"
            message:self.pending preferredStyle:UIAlertControllerStyleAlert];
        [alert addAction:[UIAlertAction actionWithTitle:@"Close" style:UIAlertActionStyleCancel handler:nil]];
        self.preview = alert;
        [parent presentViewController:alert animated:YES completion:nil];
    }
    self.pending = nil;
}

@end
