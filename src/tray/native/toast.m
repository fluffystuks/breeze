#import <AppKit/AppKit.h>

static NSPanel *toast;
static NSPoint restingOrigin;
static void (*sendInput)(int);

#import "tweed.h"

@interface MLToastView : NSView
@property(copy) NSArray<NSAttributedString *> *lines;
@property(strong) NSAttributedString *status;
@property CGFloat actionHeight;
@property unsigned lamp;
@property BOOL inside, tweed;
@property(copy) NSString *headline, *detail;
@end

@implementation MLToastView
- (BOOL)isFlipped { return YES; }
- (BOOL)acceptsFirstMouse:(NSEvent *)event { return YES; }
- (void)choose:(NSButton *)sender { sendInput((int)sender.tag); }
- (void)mouseDown:(NSEvent *)event { sendInput(0); }
- (void)mouseEntered:(NSEvent *)event { if (toast && self.window == toast) { self.inside = YES; sendInput(1); } }
- (void)mouseExited:(NSEvent *)event { if (toast && self.window == toast) { self.inside = NO; sendInput(2); } }

- (BOOL)dark {
    return [[self.effectiveAppearance bestMatchFromAppearancesWithNames:@[NSAppearanceNameAqua,NSAppearanceNameDarkAqua]] isEqual:NSAppearanceNameDarkAqua];
}
- (void)nativeLines {
    unsigned main=self.dark ? 0xF2F1ED : 0x292A28;
    NSMutableArray *lines=[NSMutableArray arrayWithObjects:
        line(@"mihomo-lite",[NSFont systemFontOfSize:12 weight:NSFontWeightSemibold],main,0),
        line(self.headline,[NSFont systemFontOfSize:14 weight:NSFontWeightMedium],main,0),nil];
    if (self.detail.length) [lines addObject:line(self.detail,[NSFont systemFontOfSize:12],self.dark?0xA8A8A9:0x74726E,0)];
    self.lines=lines;
}
- (void)viewDidChangeEffectiveAppearance {
    [super viewDidChangeEffectiveAppearance];
    if (!self.tweed && self.headline) { [self nativeLines]; self.needsDisplay=YES; }
}
- (CGFloat)layoutLines:(BOOL)draw {
    CGFloat w=self.tweed?231:292;
    CGFloat y = 0;
    CGFloat offset = draw ? (self.bounds.size.height - self.actionHeight - [self layoutLines:NO])/2 : 0;
    for (NSAttributedString *s in self.lines) {
        if (y) y += 3;
        CGFloat h = ceil([s boundingRectWithSize:NSMakeSize(w, CGFLOAT_MAX)
                                  options:NSStringDrawingUsesLineFragmentOrigin].size.height);
        if (draw) [s drawWithRect:NSMakeRect(self.tweed?58:42, y + offset, w,h)
                          options:NSStringDrawingUsesLineFragmentOrigin];
        y += h;
    }
    return y;
}
- (CGFloat)layoutHeight { return [self layoutLines:NO]; }
- (void)drawRect:(NSRect)dirty {
    CGFloat radius=14.5; // 15 pt outside the centred 1 pt stroke.
    NSBezierPath *box = [NSBezierPath bezierPathWithRoundedRect:NSInsetRect(self.bounds,.5,.5)
                                                        xRadius:radius yRadius:radius];
    [color(self.tweed?0x26241E:self.dark?0x252526:0xF7F6F3) setFill]; [box fill];
    [color(self.tweed?0x7A6950:self.dark?0x434345:0xD9D7D2) setStroke]; box.lineWidth = 1; [box stroke];
    CGFloat cy = (self.bounds.size.height-self.actionHeight)/2;
    if (self.tweed) drawLamp(cy,self.lamp);
    else {
        [color(self.lamp) setFill];
        [[NSBezierPath bezierPathWithOvalInRect:NSMakeRect(16,cy-6.5,13,13)] fill];
    }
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
    MLToastView *view = (MLToastView *)toast.contentView;
    // AppKit screen coordinates increase upwards.
    NSPoint origin = NSMakePoint(restingOrigin.x, restingOrigin.y + y);
    if (!NSEqualPoints(origin, toast.frame.origin)) [toast setFrameOrigin:origin];
    toast.alphaValue = opacity;
    if (view.lamp != lamp) {
        view.lamp = lamp;
        [view setNeedsDisplayInRect:NSMakeRect(15, NSMidY(view.bounds)-9, 25, 18)];
    }
}

static CGFloat configureToast(MLToastView *view, const char *title, const char *detail,
                              const char *status, unsigned lamp, unsigned ink) {
    view.lamp=lamp;
    if (!view.tweed) {
        view.status=nil;
        view.headline=@(title); view.detail=@(detail);
        [view nativeLines];
        return MAX(82,[view layoutHeight]+28);
    }
    NSFont *brand = brandFont(17);
    NSMutableArray *lines = [NSMutableArray arrayWithObjects:
        line(@"mihomo-lite",brand,0xDEC59B,-.7),
        line(@(title),tweedText(15),0xEEE0BF,-.2),nil];
    if (*detail) [lines addObject:line(@(detail),tweedText(12),0xB6AA90,0)];
    view.lines = lines;
    view.status = line(@(status),tweedStatus(),ink,1);
    return MAX(84,[view layoutHeight]+30);
}

void ml_toast(const char *title, const char *detail, const char *status,
              unsigned lamp, unsigned ink, double opacity, double y, bool tweed, int action, void (*event)(int)) {
    sendInput = event;
    NSPoint cursor = NSEvent.mouseLocation;
    NSScreen *screen = toast.screen ?: NSScreen.mainScreen;
    if (!toast) {
        for (NSScreen *s in NSScreen.screens) if (NSPointInRect(cursor,s.frame)) { screen = s; break; }
        toast = [[NSPanel alloc] initWithContentRect:NSMakeRect(0,0,350,84)
                styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel
                backing:NSBackingStoreBuffered defer:NO];
        toast.releasedWhenClosed = NO;
        toast.hidesOnDeactivate = NO;
        toast.hasShadow = NO;
        toast.opaque = NO;
        toast.backgroundColor = NSColor.clearColor;
        toast.animationBehavior = NSWindowAnimationBehaviorNone;
        toast.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces |
            NSWindowCollectionBehaviorFullScreenAuxiliary | NSWindowCollectionBehaviorIgnoresCycle;
        MLToastView *view = [[MLToastView alloc] initWithFrame:toast.contentView.bounds];
        toast.contentView = view;
        [view addTrackingArea:[[NSTrackingArea alloc] initWithRect:NSZeroRect
            options:NSTrackingActiveAlways | NSTrackingMouseEnteredAndExited | NSTrackingInVisibleRect
            owner:view userInfo:nil]];
    }
    MLToastView *view = (MLToastView *)toast.contentView;
    toast.level = tweed ? NSPopUpMenuWindowLevel + 1 : NSStatusWindowLevel;
    view.tweed=tweed;
    CGFloat h = configureToast(view, title, detail, status, lamp, ink);
    for (NSView *child in view.subviews.copy) [child removeFromSuperview];
    view.actionHeight = action ? 44 : 0;
    h += view.actionHeight;
    NSRect work = screen.visibleFrame;
    NSRect rect = NSMakeRect(NSMaxX(work)-370,NSMaxY(work)-20-h,350,h);
    restingOrigin = rect.origin;
    rect.origin.y += y;
    toast.alphaValue = opacity;
    [toast setFrame:rect display:NO];
    if (action) {
        BOOL switching = action != 3;
        NSButton *later = [NSButton buttonWithTitle:(switching ? @"Отмена" : @"Попозже") target:view action:@selector(choose:)];
        NSButton *upgrade = [NSButton buttonWithTitle:(switching ? @"Переключить" : @"Обновить сейчас") target:view action:@selector(choose:)];
        later.tag = 0;
        upgrade.tag = action;
        later.frame = NSMakeRect(12,h-46,120,34);
        upgrade.frame = NSMakeRect(136,h-46,202,34);
        [view addSubview:later];
        [view addSubview:upgrade];
    }
    view.needsDisplay = YES;
    if (!toast.visible) [toast orderFrontRegardless];
    BOOL inside = NSPointInRect(cursor,rect);
    if (inside != view.inside) { view.inside = inside; event(inside ? 1 : 2); }
}
