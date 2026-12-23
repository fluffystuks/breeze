#import "tweed.h"

@class MLMenu;
static MLMenu *rootMenu;
static void (*invoke)(const char *);
static id outside;
void ml_close_tweed(void);

@interface MLRow : NSButton
@property(copy) NSDictionary *entry;
@property BOOL hot;
@end

@interface MLMenu : NSPanel
@property(strong) MLMenu *child;
@property(weak) MLRow *selection;
@property(weak) MLRow *childRow;
@property(strong) NSView *list;
@property NSRect work;
- (void)select:(MLRow *)row;
- (void)open:(MLRow *)row;
- (void)moveBy:(NSInteger)step;
@end

static void fillBox(NSRect rect, CGFloat r, unsigned ink) {
    [color(ink) setFill];
    [[NSBezierPath bezierPathWithRoundedRect:rect xRadius:r yRadius:r] fill];
}

static void label(NSAttributedString *s, CGFloat x, CGFloat y, CGFloat width) {
    [s drawWithRect:NSMakeRect(x,y,width,ceil(s.size.height)+1)
        options:NSStringDrawingUsesLineFragmentOrigin|NSStringDrawingTruncatesLastVisibleLine];
}

@implementation MLRow
- (BOOL)isFlipped { return YES; }
- (BOOL)acceptsFirstMouse:(NSEvent *)event { return YES; }
- (void)mouseEntered:(NSEvent *)e {
    MLMenu *menu=(MLMenu *)self.window;
    [menu select:self];
}
- (void)mouseExited:(NSEvent *)e {
    MLMenu *menu=(MLMenu *)self.window;
    // Keep an explicitly opened submenu reachable across the window gap.
    if (menu.selection!=self) return;
    self.hot=NO;
    self.needsDisplay=YES;
    menu.selection=nil;
}
- (void)drawRect:(NSRect)dirty {
    NSDictionary *row=self.entry;
    NSString *key=row[@"id"], *title=row[@"title"], *value=row[@"value"];
    BOOL preset=[key hasPrefix:@"tool:preset:"];
    BOOL grouped=[row[@"settings"] boolValue];
    if ([key hasPrefix:@"section:"]) {
        label(line(title,tweedText(10),0xA99B80,1.4),11,9,268);
        return;
    }
    if ([key isEqual:@"separator"]) {
        fillBox(NSMakeRect(8,grouped?6:5,NSWidth(self.bounds)-16,1),0,grouped?0x514A39:0x4E4738);
        return;
    }
    if ([key isEqual:@"sub_updated"] || [key isEqual:@"sub_expiry"]) {
        label(line(title,tweedText(12),0xB6AA90,0),11,2,250);
        return;
    }
    if ([key isEqual:@"hdr"]) {
        BOOL on=[value isEqual:@"ON"], err=[value isEqual:@"ERR"], wait=[value isEqual:@"WAIT"];
        // The shared lamp is centred at x=30 in toast coordinates.
        [NSGraphicsContext saveGraphicsState];
        NSAffineTransform *shift=[NSAffineTransform transform]; [shift translateXBy:-6 yBy:0]; [shift concat];
        drawLamp(33,on?0x7CAC65:err?0xB44E39:wait?0xCC9547:0x524E42);
        [NSGraphicsContext restoreGraphicsState];
        label(line(@"mihomo-lite",brandFont(20),0xDEC59B,-.7),49,12,168);
        label(line(title,tweedText(12),0xB6AA90,0),49,39,171);
        NSAttributedString *code=line(value,tweedStatus(),
            on?0x9ABA7A:err?0xD47C66:wait?0xDBB276:0xA19884,1);
        [code drawAtPoint:NSMakePoint(261-code.size.width,26)];
        return;
    }
    if (self.hot || self.highlighted) fillBox(self.bounds,7,self.highlighted?0x514733:0x403B2E);
    BOOL checked=[row[@"checked"] boolValue];
    CGFloat end=NSWidth(self.bounds)-11;
    if ([key isEqual:@"vpn_on"] || [key isEqual:@"vpn_off"]) {
        fillBox(NSMakeRect(232,9,29,15),3,0x6B604C);
        fillBox(NSMakeRect(233,10,27,13),2,0x1B1A15);
        fillBox(NSMakeRect(checked?248:235,12,10,9),1,[value isEqual:@"WAIT"]?0xCC9547:checked?0x9ABA7A:0x887E69);
        end=226;
    } else if (preset || [row[@"children"] count] || [key isEqual:@"check_update"]) {
        if (preset) {
            if (checked) label(line(@"✓",[NSFont systemFontOfSize:18],0xA6BC88,0),end-17,5,19);
            end-=23;
        }
        if ([row[@"children"] count]) {
            label(line(@"›",[NSFont systemFontOfSize:19],0xB6AA90,0),end-9,4,12);
            end-=19;
        }
        if (value.length) {
            NSAttributedString *detail=line(value,tweedText(12),0xB6AA90,0);
            end-=MIN(125,detail.size.width);
            label(detail,end,9,126); end-=6;
        }
    } else if (grouped && checked) {
        label(line(@"✓",[NSFont systemFontOfSize:18],0xA6BC88,0),end-17,5,19);
        end-=23;
    } else if (checked || [key isEqual:@"ui"]) {
        label(line(checked?@"✓":@"↗",[NSFont systemFontOfSize:13],checked?0x9ABA7A:0xB6AA90,0),247,NSMidY(self.bounds)-8,16);
        end=241;
    }
    if (NSHeight(self.bounds)>33 && [key isEqual:@"toggle_autocheck"]) {
        [line(title,tweedText(grouped?14:13.5),self.enabled?0xEEE0BF:0x9E9178,0)
            drawWithRect:NSMakeRect(11,7,226,42)
            options:NSStringDrawingUsesLineFragmentOrigin|NSStringDrawingTruncatesLastVisibleLine];
        return;
    }
    label(line(title,tweedText((grouped || preset)?14:13.5),!self.enabled && !(preset && checked)?0x9E9178:[key isEqual:@"quit"]?0xC3B69C:0xEEE0BF,0),11,8,end-11);
}
@end

@interface MLList : NSView @end
@implementation MLList
- (BOOL)isFlipped { return YES; }
@end
@interface MLBorder : NSView @end
@implementation MLBorder
- (void)drawRect:(NSRect)dirty {
    fillBox(self.bounds,15,0x7A6950);
    fillBox(NSInsetRect(self.bounds,1,1),14,0x26241E);
}
@end

@implementation MLMenu
- (void)close {
    self.list=nil;
    self.contentView=nil;
    [super close];
}
- (BOOL)canBecomeKeyWindow { return self==rootMenu; }
- (void)resignKeyWindow {
    [super resignKeyWindow];
    if (self==rootMenu) ml_close_tweed();
}
- (void)discardChild {
    if (!self.child) return;
    self.childRow=nil;
    [self.child discardChild];
    [self removeChildWindow:self.child];
    [self.child close]; self.child=nil;
}
- (void)select:(MLRow *)row {
    if (self.selection==row) return;
    self.selection.hot=NO; self.selection.needsDisplay=YES;
    self.selection=row.enabled?row:nil;
    self.selection.hot=YES; self.selection.needsDisplay=YES;
    if (self.selection) NSAccessibilityPostNotification(row,NSAccessibilityFocusedUIElementChangedNotification);
}
- (void)moveBy:(NSInteger)step {
    NSArray *rows=self.list.subviews;
    NSInteger n=rows.count, i=self.selection?[rows indexOfObjectIdenticalTo:self.selection]:(step>0?-1:0);
    for (NSInteger k=0;k<n;k++) {
        i=(i+step+n)%n;
        MLRow *r=rows[i];
        if (r.enabled) { [self select:r]; [r scrollRectToVisible:r.bounds]; return; }
    }
}
- (void)keyDown:(NSEvent *)event {
    MLMenu *m=self;
    while (m.child) m=m.child;
    switch (event.keyCode) {
        case 53: ml_close_tweed(); break;
        case 125: case 126: [m moveBy:event.keyCode==125?1:-1]; break;
        case 123: [(MLMenu *)m.parentWindow discardChild]; break;
        case 124: case 36: case 76: case 49:
            if (!m.selection || (event.keyCode==124 && ![m.selection.entry[@"children"] count])) return;
            [m open:m.selection]; [m.child moveBy:1]; break;
        default: [super keyDown:event];
    }
}
- (void)open:(MLRow *)row {
    if (!row.enabled) return;
    BOOL closing=self.child && self.childRow==row;
    [self discardChild];
    if (closing) return;
    NSArray *children=row.entry[@"children"];
    if (!children.count) {
        NSString *key=row.entry[@"id"];
        if ([@[@"servers",@"ui",@"quit",@"upgrade_client"] containsObject:key]) ml_close_tweed();
        invoke(key.UTF8String); return;
    }
    [self select:row];
    NSRect r=[self convertRectToScreen:[row convertRect:row.bounds toView:nil]];
    self.child=[[MLMenu alloc] initRows:children anchor:r work:self.work submenu:YES];
    self.childRow=row;
    [self addChildWindow:self.child ordered:NSWindowAbove];
    [self.child orderFrontRegardless];
    NSAccessibilityPostNotification(self.child.list,NSAccessibilityCreatedNotification);
}
- (instancetype)initRows:(NSArray *)rows anchor:(NSRect)a work:(NSRect)work submenu:(BOOL)sub {
    MLList *list=[[MLList alloc] initWithFrame:NSZeroRect];
    BOOL grouped=[rows.firstObject[@"settings"] boolValue];
    CGFloat width=grouped?304:286;
    CGFloat y=0;
    for (NSDictionary *entry in rows) {
        NSString *key=entry[@"id"];
        CGFloat h=[key isEqual:@"hdr"]?66:[key isEqual:@"separator"]?(grouped?13:11):33;
        if ([key hasPrefix:@"section:"]) h=27;
        if ([key isEqual:@"toggle_autocheck"] && [entry[@"title"] length]>32) h=50;
        if ([key isEqual:@"sub_updated"] || [key isEqual:@"sub_expiry"]) h=20;
        MLRow *r=[[MLRow alloc] initWithFrame:NSMakeRect(0,y,width-14,h)];
        r.entry=entry; r.bordered=NO; r.enabled=[entry[@"enabled"] boolValue];
        r.title=entry[@"title"]; if (r.title.length>24) r.toolTip=r.title;
        r.accessibilityLabel=[NSString stringWithFormat:@"%@ %@",r.title,entry[@"value"]];
        r.accessibilityValue=entry[@"checked"];
        if ([key isEqual:@"separator"]) r.accessibilityElement=NO;
        r.action=@selector(open:);
        [r addTrackingArea:[[NSTrackingArea alloc] initWithRect:NSZeroRect
            options:NSTrackingMouseEnteredAndExited|NSTrackingActiveAlways|NSTrackingInVisibleRect owner:r userInfo:nil]];
        [list addSubview:r]; y+=h;
    }
    list.frame=NSMakeRect(0,0,width-14,y);
    CGFloat h=MIN(y+14,NSHeight(work));
    CGFloat x=sub?NSMaxX(a)+7:NSMidX(a)-width/2;
    if (sub && x+width>NSMaxX(work)) x=NSMinX(a)-width-7;
    x=MAX(NSMinX(work),MIN(x,NSMaxX(work)-width));
    CGFloat top=MIN(NSMaxY(work),sub?NSMaxY(a)+7:NSMinY(a)-3);
    NSRect frame=NSMakeRect(round(x),MAX(NSMinY(work),top-h),width,h);
    self=[super initWithContentRect:frame styleMask:NSWindowStyleMaskBorderless|NSWindowStyleMaskNonactivatingPanel
        backing:NSBackingStoreBuffered defer:NO];
    if (!self) return nil;
    for (MLRow *r in list.subviews) r.target=self;
    self.work=work; self.list=list; self.releasedWhenClosed=NO; self.opaque=NO; self.backgroundColor=NSColor.clearColor;
    self.hasShadow=YES; self.hidesOnDeactivate=NO; self.level=NSPopUpMenuWindowLevel;
    self.animationBehavior=NSWindowAnimationBehaviorNone;
    self.contentView=[[MLBorder alloc] initWithFrame:NSMakeRect(0,0,width,h)];
    NSScrollView *scroll=[[NSScrollView alloc] initWithFrame:NSMakeRect(7,7,width-14,h-14)];
    scroll.drawsBackground=NO; scroll.documentView=list;
    [self.contentView addSubview:scroll];
    return self;
}
@end

void ml_close_tweed(void) {
    if (outside) { [NSEvent removeMonitor:outside]; outside=nil; }
    MLMenu *old=rootMenu; rootMenu=nil;
    [old discardChild]; [old close];
}
bool ml_tweed_visible(void) { return rootMenu.visible; }

void ml_refresh_tweed(const char *json) {
    if (!rootMenu.visible) return;
    NSArray *rows=[NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:json length:strlen(json)] options:0 error:nil];
    NSRect frame=rootMenu.frame;
    NSRect anchor=NSMakeRect(NSMidX(frame),NSMaxY(frame)+3,0,0);
    MLMenu *old=rootMenu;
    rootMenu=[[MLMenu alloc] initRows:rows anchor:anchor work:old.work submenu:NO];
    [rootMenu makeKeyAndOrderFront:nil];
    // Items may move as the connection changes. Match open sections by title.
    MLMenu *next=rootMenu;
    for (MLMenu *prior=old; prior && next; prior=prior.child) {
        MLRow *target=prior.childRow ?: prior.selection;
        if (!target) break;
        for (MLRow *row in next.list.subviews) {
            BOOL branch=[target.entry[@"children"] count]>0;
            if (branch ? (![row.entry[@"children"] count] || ![row.title isEqual:target.title])
                       : ![row.entry[@"id"] isEqual:target.entry[@"id"]]) continue;
            [next select:row];
            [row scrollRectToVisible:row.bounds];
            if (prior.child && branch) [next open:row];
            break;
        }
        next=next.child;
    }
    [old discardChild];
    [old close];
}

void ml_tweed(const char *json, void (*action)(const char *)) {
    if (rootMenu) { ml_close_tweed(); return; }
    invoke=action;
    NSArray *rows=[NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:json length:strlen(json)] options:0 error:nil];
    NSWindow *anchor=NSApp.currentEvent.window;
    rootMenu=[[MLMenu alloc] initRows:rows anchor:anchor.frame work:(anchor.screen?:NSScreen.mainScreen).visibleFrame submenu:NO];
    [rootMenu makeKeyAndOrderFront:nil];
    outside=[NSEvent addGlobalMonitorForEventsMatchingMask:NSEventMaskLeftMouseDown|NSEventMaskRightMouseDown|NSEventMaskOtherMouseDown
        handler:^(NSEvent *e){ (void)e; ml_close_tweed(); }];
}
static NSStatusBarButton *trayButton;

static bool darkAppearance(NSAppearance *appearance) {
    NSAppearanceName match = [appearance
        bestMatchFromAppearancesWithNames:@[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]];
    return [match isEqualToString:NSAppearanceNameDarkAqua];
}

@interface MLTrayAppearanceObserver : NSObject
@end

static MLTrayAppearanceObserver *trayAppearanceObserver;
static void (*trayAppearanceChanged)(void);
static bool lastTrayDarkAppearance;

// Status changes during layout must use the same settled theme as the observer.
bool ml_tray_dark_appearance(void) {
    return trayButton ? lastTrayDarkAppearance : darkAppearance(NSApp.effectiveAppearance);
}

@implementation MLTrayAppearanceObserver
- (void)observeValueForKeyPath:(NSString *)keyPath ofObject:(id)object
                       change:(NSDictionary *)change context:(void *)context {
    // Setting the status image can transiently change effectiveAppearance
    // during layout. Only publish the final appearance after layout settles.
    [NSObject cancelPreviousPerformRequestsWithTarget:self selector:@selector(refresh) object:nil];
    [self performSelector:@selector(refresh) withObject:nil afterDelay:0.15];
}
- (void)refresh {
    bool dark = darkAppearance(trayButton.effectiveAppearance);
    if (dark != lastTrayDarkAppearance) {
        lastTrayDarkAppearance = dark;
        trayAppearanceChanged();
    }
}
@end

void ml_tray_watch_appearance(const void *statusItem, void (*changed)(void)) {
    trayButton = ((__bridge NSStatusItem *)statusItem).button;
    if (!trayButton) return;
    trayAppearanceChanged = changed;
    lastTrayDarkAppearance = darkAppearance(trayButton.effectiveAppearance);
    trayAppearanceObserver = [MLTrayAppearanceObserver new];
    [trayButton addObserver:trayAppearanceObserver forKeyPath:@"effectiveAppearance" options:0 context:NULL];
    changed();
}

void ml_tray_stop_watching_appearance(void) {
    if (!trayAppearanceObserver) return;
    [NSObject cancelPreviousPerformRequestsWithTarget:trayAppearanceObserver];
    [trayButton removeObserver:trayAppearanceObserver forKeyPath:@"effectiveAppearance"];
    trayAppearanceObserver = nil;
    trayButton = nil;
    trayAppearanceChanged = NULL;
}
