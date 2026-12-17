#import <AppKit/AppKit.h>

static NSPanel *toast;
static NSPoint restingOrigin;
static void (*sendInput)(int);

static NSColor *color(unsigned hex) {
    return [NSColor colorWithSRGBRed:(hex >> 16) / 255.0 green:((hex >> 8) & 255) / 255.0
                              blue:(hex & 255) / 255.0 alpha:1];
}

static NSAttributedString *line(NSString *text, NSFont *font, unsigned ink, CGFloat spacing) {
    return [[NSAttributedString alloc] initWithString:text attributes:@{
        NSFontAttributeName:font, NSForegroundColorAttributeName:color(ink), NSKernAttributeName:@(spacing)
    }];
}

@interface TweedView : NSView
@property(copy) NSArray<NSAttributedString *> *lines;
@property(strong) NSAttributedString *status;
@property unsigned lamp;
@property BOOL inside;
@end

@implementation TweedView
- (BOOL)isFlipped { return YES; }
- (BOOL)acceptsFirstMouse:(NSEvent *)event { return YES; }
- (void)mouseDown:(NSEvent *)event { sendInput(0); }
- (void)mouseEntered:(NSEvent *)event { if (toast && self.window == toast) { self.inside = YES; sendInput(1); } }
- (void)mouseExited:(NSEvent *)event { if (toast && self.window == toast) { self.inside = NO; sendInput(2); } }

- (CGFloat)layoutLines:(BOOL)draw {
    CGFloat y = 0;
    CGFloat offset = draw ? (self.bounds.size.height - [self layoutLines:NO])/2 : 0;
    for (NSAttributedString *s in self.lines) {
        if (y) y += 3;
        CGFloat h = ceil([s boundingRectWithSize:NSMakeSize(231, CGFLOAT_MAX)
                                  options:NSStringDrawingUsesLineFragmentOrigin].size.height);
        if (draw) [s drawWithRect:NSMakeRect(58, y + offset, 231,h)
                          options:NSStringDrawingUsesLineFragmentOrigin];
        y += h;
    }
    return y;
}
- (CGFloat)layoutHeight { return [self layoutLines:NO]; }
- (void)drawRect:(NSRect)dirty {
    NSBezierPath *box = [NSBezierPath bezierPathWithRoundedRect:NSInsetRect(self.bounds,.5,.5)
                                                        xRadius:5.5 yRadius:5.5];
    [color(0x26241E) setFill]; [box fill];
    [color(0x7A6950) setStroke]; box.lineWidth = 1; [box stroke];
    CGFloat cy = self.bounds.size.height/2;
    for (NSNumber *d in @[@26,@22,@16]) {
        CGFloat r = d.doubleValue/2;
        [color(r==13 ? 0x918775 : r==11 ? 0x161710 : self.lamp) setFill];
        [[NSBezierPath bezierPathWithOvalInRect:NSMakeRect(30-r,cy-r,2*r,2*r)] fill];
    }
    [[NSColor colorWithWhite:1 alpha:.34] setFill];
    [[NSBezierPath bezierPathWithOvalInRect:NSMakeRect(25,cy-5,5,5)] fill];
    [self layoutLines:YES];
    NSSize size = self.status.size;
    [self.status drawAtPoint:NSMakePoint(333-size.width,cy-size.height/2)];
}
@end

void ml_hide_toast(void) {
    [toast close];
    toast = nil;
}

bool ml_toast_motion_enabled(void) {
    return !NSWorkspace.sharedWorkspace.accessibilityDisplayShouldReduceMotion;
}

void ml_toast_frame(double opacity, double y, unsigned lamp) {
    if (!toast) return;
    TweedView *view = (TweedView *)toast.contentView;
    // AppKit screen coordinates increase upwards.
    NSPoint origin = NSMakePoint(restingOrigin.x, restingOrigin.y - y);
    if (!NSEqualPoints(origin, toast.frame.origin)) [toast setFrameOrigin:origin];
    toast.alphaValue = opacity;
    if (view.lamp != lamp) {
        view.lamp = lamp;
        [view setNeedsDisplayInRect:NSMakeRect(21, NSMidY(view.bounds)-9, 18, 18)];
    }
}

static CGFloat configureToast(TweedView *view, const char *title, const char *detail,
                              const char *status, unsigned lamp, unsigned ink) {
    NSFont *brand = [NSFont systemFontOfSize:17 weight:NSFontWeightSemibold];
    NSMutableArray *lines = [NSMutableArray arrayWithObjects:
        line(@"mihomo-lite",brand,0xDEC59B,0),
        line(@(title),[NSFont systemFontOfSize:15 weight:NSFontWeightMedium],0xEEE0BF,-.2),nil];
    if (*detail) [lines addObject:line(@(detail),[NSFont systemFontOfSize:12],0xB6AA90,0)];
    view.lines = lines;
    view.lamp = lamp;
    view.status = line(@(status),[NSFont monospacedSystemFontOfSize:11 weight:NSFontWeightRegular],ink,1);
    return MAX(84,[view layoutHeight]+30);
}

void ml_toast(const char *title, const char *detail, const char *status,
              unsigned lamp, unsigned ink, double opacity, double y, void (*event)(int)) {
    sendInput = event;
    NSPoint cursor = NSEvent.mouseLocation;
    NSScreen *screen = toast.screen ?: NSScreen.mainScreen;
    if (!toast) {
        for (NSScreen *s in NSScreen.screens) if (NSPointInRect(cursor,s.frame)) { screen = s; break; }
        toast = [[NSPanel alloc] initWithContentRect:NSMakeRect(0,0,350,84)
                styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel
                backing:NSBackingStoreBuffered defer:NO];
        toast.releasedWhenClosed = NO;
        toast.level = NSStatusWindowLevel;
        toast.hidesOnDeactivate = NO;
        toast.hasShadow = NO;
        toast.opaque = NO;
        toast.backgroundColor = NSColor.clearColor;
        toast.animationBehavior = NSWindowAnimationBehaviorNone;
        toast.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces |
            NSWindowCollectionBehaviorFullScreenAuxiliary | NSWindowCollectionBehaviorIgnoresCycle;
        TweedView *view = [[TweedView alloc] initWithFrame:toast.contentView.bounds];
        toast.contentView = view;
        [view addTrackingArea:[[NSTrackingArea alloc] initWithRect:NSZeroRect
            options:NSTrackingActiveAlways | NSTrackingMouseEnteredAndExited | NSTrackingInVisibleRect
            owner:view userInfo:nil]];
    }
    TweedView *view = (TweedView *)toast.contentView;
    CGFloat h = configureToast(view, title, detail, status, lamp, ink);
    NSRect work = screen.visibleFrame;
    NSRect rect = NSMakeRect(NSMaxX(work)-370,NSMinY(work)+20,350,h);
    restingOrigin = rect.origin;
    rect.origin.y -= y;
    toast.alphaValue = opacity;
    [toast setFrame:rect display:NO];
    view.needsDisplay = YES;
    if (!toast.visible) [toast orderFrontRegardless];
    BOOL inside = NSPointInRect(cursor,rect);
    if (inside != view.inside) { view.inside = inside; event(inside ? 1 : 2); }
}
