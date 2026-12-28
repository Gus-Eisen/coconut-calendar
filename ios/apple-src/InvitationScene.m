#import <UIKit/UIKit.h>
#import <fcntl.h>

// Rust consumes the descriptor while the read is coordinated. Negative values report errors.
extern void coconut_invitation_open(int fd);

@interface CoconutInvitationScene : UIResponder <UIWindowSceneDelegate>
@property(nonatomic, strong) id<UIWindowSceneDelegate> links;
@property(nonatomic) BOOL reading;
@end

// The plist alone cannot pull the scene delegate out of a static archive.
Class coconut_invitation_scene(void) {
    return CoconutInvitationScene.class;
}

@implementation CoconutInvitationScene

- (void)scene:(UIScene *)scene willConnectToSession:(UISceneSession *)session
    options:(UISceneConnectionOptions *)options {
    self.links = [NSClassFromString(@"MaverickSceneDelegate") new];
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
    NSUInteger count = 0;
    for (UIOpenURLContext *context in contexts) {
        if (context.URL.isFileURL) {
            file = context;
            count++;
        } else {
            [self.links scene:scene openURLContexts:[NSSet setWithObject:context]];
        }
    }
    if (!file) { return; }
    if (count != 1 || self.reading) {
        coconut_invitation_open(-2);
        return;
    }

    NSURL *url = file.URL;
    BOOL inPlace = file.options.openInPlace;
    self.reading = YES;
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        [CoconutInvitationScene readInvitation:url inPlace:inPlace];
        dispatch_async(dispatch_get_main_queue(), ^{ self.reading = NO; });
    });
}

+ (void)readInvitation:(NSURL *)url inPlace:(BOOL)inPlace {
    if (!url.isFileURL || url.host.length || url.user || url.password || url.port || url.query || url.fragment
        || !url.path.isAbsolutePath || ![url.pathExtension.lowercaseString isEqualToString:@"ics"]) {
        coconut_invitation_open(-1);
        return;
    }

    BOOL scoped = [url startAccessingSecurityScopedResource];
    __block BOOL delivered = NO;
    void (^read)(NSURL *) = ^(NSURL *location) {
        const char *path = location.fileSystemRepresentation;
        if (!path) { return; }
        int fd = open(path, O_RDONLY | O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK);
        coconut_invitation_open(fd);
        delivered = YES;
    };
    if (inPlace || scoped) {
        NSFileCoordinator *coordinator = [[NSFileCoordinator alloc] initWithFilePresenter:nil];
        [coordinator coordinateReadingItemAtURL:url options:NSFileCoordinatorReadingWithoutChanges
            error:nil byAccessor:read];
    } else {
        read(url);
    }
    if (scoped) { [url stopAccessingSecurityScopedResource]; }
    if (!delivered) { coconut_invitation_open(-1); }
}

@end
