#import <AppKit/AppKit.h>
#import <QuartzCore/QuartzCore.h>

static NSPopover *popover;
static NSDictionary *state;
static NSMenu *settingsMenu;


static void (*dispatchAction)(const char *);

static NSColor *rgb(unsigned value) {
    return [NSColor colorWithSRGBRed:(value >> 16) / 255.0
                              green:((value >> 8) & 255) / 255.0
                               blue:(value & 255) / 255.0 alpha:1];
}

@interface MLPanel : NSViewController <NSPopoverDelegate>
@property BOOL showingSettings;
@property (strong) NSMutableArray<NSMenuItem *> *settingsItems;
- (void)render;
@end

@implementation MLPanel
- (void)popoverDidClose:(NSNotification *)notification {
    if (notification.object == popover) {
        popover = nil;
        state = nil;
    }
}

- (void)loadView {
    self.view = [[NSView alloc] initWithFrame:NSMakeRect(0, 0, 340, 344)];
    self.view.wantsLayer = YES;
    self.view.layer.backgroundColor = rgb(0x121824).CGColor;
    self.view.appearance = [NSAppearance appearanceNamed:NSAppearanceNameVibrantDark];
}

- (void)label:(NSString *)text y:(CGFloat)y size:(CGFloat)size color:(NSColor *)color {
    NSTextField *field = [NSTextField labelWithString:text];
    field.font = [NSFont systemFontOfSize:size weight:NSFontWeightMedium];
    field.textColor = color;
    field.alignment = NSTextAlignmentCenter;
    field.lineBreakMode = NSLineBreakByTruncatingTail;
    field.toolTip = text;
    field.frame = NSMakeRect(16, y, 308, size + 6);
    [self.view addSubview:field];
}

- (void)clicked:(NSControl *)control {
    NSString *action = control.identifier;
    if ([action isEqual:@"settings"]) {
        self.showingSettings = YES;
        [self render];
        return;
    }
    if ([action isEqual:@"back"]) {
        self.showingSettings = NO;
        [self render];
        return;
    }
    if ([control isKindOfClass:NSPopUpButton.class]) {
        action = ((NSPopUpButton *)control).selectedItem.representedObject;
    } else if ([control isKindOfClass:NSSegmentedControl.class]) {
        NSInteger index = ((NSSegmentedControl *)control).selectedSegment;
        if (index < 0) return;
        action = @[@"mode:rule", @"mode:global", @"mode:direct"][index];
    }
    if (action) {
        [popover performClose:nil];
        dispatchAction(action.UTF8String);
    }
}

- (NSButton *)button:(NSString *)title id:(NSString *)action frame:(NSRect)frame {
    NSButton *button = [NSButton buttonWithTitle:title target:self action:@selector(clicked:)];
    button.identifier = action;
    button.frame = frame;
    button.bordered = NO;
    button.font = [NSFont systemFontOfSize:14 weight:NSFontWeightMedium];
    button.contentTintColor = rgb(0xe4ecfa);
    button.wantsLayer = YES;
    button.layer.cornerRadius = 9;
    button.layer.backgroundColor = rgb(0x252f41).CGColor;
    [self.view addSubview:button];
    return button;
}

- (void)activateSetting:(NSControl *)control {
    NSInteger index = control.tag;
    if ([control isKindOfClass:NSSegmentedControl.class])
        index = ((NSSegmentedControl *)control).selectedSegment;
    if (index < 0 || index >= (NSInteger)self.settingsItems.count) return;
    NSMenuItem *item = self.settingsItems[index];
    NSMenu *menu = item.menu;
    NSInteger position = [menu indexOfItem:item];
    if (menu && position >= 0 && item.enabled) [menu performActionForItemAtIndex:position];
}

- (void)caption:(NSString *)text top:(CGFloat)top width:(CGFloat)width heading:(BOOL)heading {
    NSTextField *field = [NSTextField labelWithString:text];
    field.font = [NSFont systemFontOfSize:heading ? 15 : 13
                                  weight:heading ? NSFontWeightSemibold : NSFontWeightRegular];
    field.textColor = rgb(heading ? 0xf1f5ff : 0xbac8dc);
    field.frame = NSMakeRect(26, 344 - top - 20, width, 20);
    field.lineBreakMode = NSLineBreakByTruncatingTail;
    field.toolTip = text;
    [self.view addSubview:field];
}

- (void)cardAt:(CGFloat)top height:(CGFloat)height {
    NSView *card = [[NSView alloc] initWithFrame:NSMakeRect(14, 344 - top - height, 312, height)];
    card.wantsLayer = YES;
    card.layer.cornerRadius = 13;
    card.layer.backgroundColor = rgb(0x202a3a).CGColor;
    [self.view addSubview:card];
}

- (void)settingButton:(NSMenuItem *)item top:(CGFloat)top {
    NSButton *button = [NSButton buttonWithTitle:item.title target:self action:@selector(activateSetting:)];
    button.tag = self.settingsItems.count;
    [self.settingsItems addObject:item];
    button.enabled = item.enabled;
    button.bezelStyle = NSBezelStyleRounded;
    button.font = [NSFont systemFontOfSize:13 weight:NSFontWeightMedium];
    button.frame = NSMakeRect(21, 344 - top - 32, 298, 32);
    [self.view addSubview:button];
}

- (void)renderSettings {
    [self label:@"Настройки" y:305 size:18 color:rgb(0xe4ecfa)];
    [self button:@"‹ Назад" id:@"back" frame:NSMakeRect(14, 303, 74, 30)];
    self.settingsItems = [NSMutableArray new];
    // build_settings supplies an optional core submenu, version, action and auto-check.
    // The last submenu is the native interface picker.
    if (!settingsMenu.numberOfItems) return;
    NSArray<NSMenuItem *> *rows = [settingsMenu.itemArray subarrayWithRange:NSMakeRange(0, settingsMenu.numberOfItems - 1)];
    [self button:@"Lite" id:@"tray:lite" frame:NSMakeRect(266, 303, 60, 30)].toolTip = @"Перейти на системное меню";
    NSMenu *cores = rows.firstObject.submenu;
    CGFloat top = 52;
    if (cores.numberOfItems >= 3) {
        [self cardAt:top height:140];
        [self caption:@"Ядро VPN" top:top+10 width:284 heading:YES];
        [self caption:@"MeowZ — экспериментальное ядро" top:top+31 width:284 heading:NO];
        NSSegmentedControl *choice = [NSSegmentedControl segmentedControlWithLabels:@[@"mihomo", @"MeowZ"]
            trackingMode:NSSegmentSwitchTrackingSelectOne target:self action:@selector(activateSetting:)];
        choice.frame = NSMakeRect(26, 344-top-82, 288, 28);
        choice.segmentDistribution = NSSegmentDistributionFillEqually;
        choice.selectedSegment = -1;
        [choice setAccessibilityLabel:@"Ядро VPN"];
        for (NSInteger i = 0; i < 2; i++) {
            NSMenuItem *item = [cores itemAtIndex:i];
            [self.settingsItems addObject:item];
            if (item.state == NSControlStateValueOn) choice.selectedSegment = i;
            [choice setEnabled:item.enabled || item.state == NSControlStateValueOn forSegment:i];
        }
        [self.view addSubview:choice];
        if (cores.numberOfItems > 3)
            [self settingButton:[cores itemAtIndex:2] top:top+92];
        else {
            NSTextField *note = [NSTextField wrappingLabelWithString:cores.itemArray.lastObject.title];
            note.font = [NSFont systemFontOfSize:13];
            note.textColor = rgb(0xbac8dc);
            note.frame = NSMakeRect(26, 344-top-134, 288, 36);
            note.toolTip = note.stringValue;
            [self.view addSubview:note];
        }
        top += 150;
    }
    NSUInteger first = cores ? 1 : 0;
    if (rows.count < first + 2) return;
    [self cardAt:top height:128];
    [self caption:rows[first].title top:top+12 width:288 heading:YES];
    NSMenuItem *automatic = rows.lastObject;
    if (@available(macOS 10.15, *)) {
        [self caption:automatic.title top:top+46 width:228 heading:NO];
        NSSwitch *toggle = [NSSwitch new];
        toggle.state = automatic.state;
        toggle.enabled = automatic.enabled;
        toggle.target = self;
        toggle.action = @selector(activateSetting:);
        toggle.tag = self.settingsItems.count;
        [self.settingsItems addObject:automatic];
        [toggle setAccessibilityLabel:automatic.title];
        toggle.frame = NSMakeRect(260, 344-top-68, 54, 24);
        [self.view addSubview:toggle];
    } else {
        [self settingButton:automatic top:top+40];
    }
    if (rows.count > first + 2) [self settingButton:rows[first+1] top:top+83];
}

- (void)render {
    for (NSView *child in self.view.subviews.copy) [child removeFromSuperview];
    if (self.showingSettings) {
        [self renderSettings];
        return;
    }
    self.settingsItems = nil;
    BOOL running = [state[@"running"] boolValue];
    BOOL ready = [state[@"ready"] boolValue];
    BOOL selectable = [state[@"select"] boolValue];
    NSColor *muted = rgb(0xa6b6cc);
    NSColor *accent = [state[@"active"] boolValue] ? rgb(0x54e2bb)
                      : running ? rgb(0xffbf69) : rgb(0x91adff);
    [self label:@"mihomo-lite" y:309 size:13 color:muted];

    CALayer *halo = [CALayer layer];
    halo.frame = NSMakeRect(118, 195, 104, 104);
    halo.cornerRadius = 52;
    halo.backgroundColor = [accent colorWithAlphaComponent:0.11].CGColor;
    halo.borderColor = [accent colorWithAlphaComponent:0.28].CGColor;
    halo.borderWidth = 1;
    NSView *ring = [[NSView alloc] initWithFrame:halo.frame];
    ring.layer = halo;
    ring.wantsLayer = YES;
    [self.view addSubview:ring];
    NSButton *power = [self button:@"⏻" id:running ? @"vpn_off" : @"vpn_on"
                             frame:NSMakeRect(129, 206, 82, 82)];
    power.layer.cornerRadius = 41;
    power.layer.backgroundColor = accent.CGColor;
    power.toolTip = running ? @"Отключить VPN" : @"Подключиться";
    [power setAccessibilityLabel:power.toolTip];
    power.enabled = [state[@"power"] boolValue];
    power.attributedTitle = [[NSAttributedString alloc] initWithString:@"⏻" attributes:@{
        NSFontAttributeName: [NSFont systemFontOfSize:38 weight:NSFontWeightMedium],
        NSForegroundColorAttributeName: rgb(0x102034)
    }];
    if (@available(macOS 11.0, *)) {
        NSImage *image = [NSImage imageWithSystemSymbolName:@"power" accessibilityDescription:power.toolTip];
        if (image) {
            power.image = [image imageWithSymbolConfiguration:
                [NSImageSymbolConfiguration configurationWithPointSize:34 weight:NSFontWeightMedium]];
            power.imagePosition = NSImageOnly;
            power.contentTintColor = rgb(0x102034);
        }
    }
    [self label:state[@"status"] y:161 size:21 color:accent];
    NSString *server = state[@"server"];
    NSNumber *delay = state[@"delay"] == NSNull.null ? nil : state[@"delay"];
    NSString *detail = delay.integerValue > 0 ?
        [NSString stringWithFormat:@"%@  ·  %@ мс", server, delay] : server;
    if (!detail.length) detail = running ? @"Нет данных о сервере" : @"Нажмите для подключения";
    if (state[@"error"] != NSNull.null) detail = state[@"error"];
    [self label:detail y:138 size:13 color:muted];

    NSPopUpButton *nodes = [[NSPopUpButton alloc] initWithFrame:NSMakeRect(17, 94, 306, 30) pullsDown:NO];
    nodes.font = [NSFont systemFontOfSize:14];
    nodes.target = self;
    nodes.action = @selector(clicked:);
    nodes.enabled = selectable;
    [nodes setAccessibilityLabel:@"Выбор сервера"];
    [nodes addItemWithTitle:@"Выбрать сервер"];
    nodes.lastItem.enabled = NO;
    for (NSString *name in state[@"nodes"]) {
        NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:name action:nil keyEquivalent:@""];
        item.representedObject = [@"node:" stringByAppendingString:name];
        [nodes.menu addItem:item];
        if ([name isEqual:state[@"current"]]) [nodes selectItem:item];
    }
    [self.view addSubview:nodes];

    NSSegmentedControl *mode = [NSSegmentedControl segmentedControlWithLabels:
        @[@"По правилам", @"Всё через VPN", @"Напрямую"] trackingMode:NSSegmentSwitchTrackingSelectOne
        target:self action:@selector(clicked:)];
    mode.font = [NSFont systemFontOfSize:13];
    mode.frame = NSMakeRect(18, 58, 304, 28);
    mode.segmentDistribution = NSSegmentDistributionFillProportionally;
    NSUInteger index = [@[@"rule", @"global", @"direct"] indexOfObject:state[@"mode"]];
    mode.selectedSegment = ready && index != NSNotFound ? (NSInteger)index : -1;
    mode.enabled = ready;
    [self.view addSubview:mode];
    [self button:@"Настройки" id:@"settings" frame:NSMakeRect(12, 9, 154, 42)];
    NSButton *routing = [self button:@"Маршрутизация" id:@"ui"
                               frame:NSMakeRect(174, 9, 154, 42)];

    routing.enabled = ready;
}
@end

void ml_settings(void *menu) {
    settingsMenu = (__bridge NSMenu *)menu;
    if (!menu) {
        [popover performClose:nil];
        return;
    }
    MLPanel *panel = (MLPanel *)popover.contentViewController;
    if (popover.shown && panel.showingSettings) [panel render];
}

void ml_update(const char *json, void (*action)(const char *)) {
    dispatchAction = action;
    NSData *data = [NSData dataWithBytes:json length:strlen(json)];
    state = [NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
    MLPanel *panel = (MLPanel *)popover.contentViewController;
    if (popover.shown && !panel.showingSettings) [panel render];
}

bool ml_shown(void) { return popover.shown; }

void ml_toggle(void) {
    if (popover.shown) {
        [popover performClose:nil];
        return;
    }
    NSView *anchor = NSApp.currentEvent.window.contentView;
    if (!anchor) return;
    if (!popover) {
        popover = [NSPopover new];
        popover.behavior = NSPopoverBehaviorTransient;
        MLPanel *controller = [MLPanel new];
        popover.contentViewController = controller;
        popover.delegate = controller;
    }
    MLPanel *panel = (MLPanel *)popover.contentViewController;
    panel.showingSettings = NO;
    [panel render];
    [popover showRelativeToRect:anchor.bounds ofView:anchor preferredEdge:NSMinYEdge];
}

// A single non-activating panel for user-initiated actions, including Lite mode.
void ml_notice(const char *text, bool busy, bool failed) {
    static NSPanel *card;
    static NSUInteger generation;
    NSUInteger current = ++generation;
    if (!card) {
        card = [[NSPanel alloc] initWithContentRect:NSMakeRect(0, 0, 348, 90)
            styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel
            backing:NSBackingStoreBuffered defer:NO];
        card.releasedWhenClosed = NO; // ARC owns the panel until the latest notice expires.
        card.opaque = NO;
        card.backgroundColor = NSColor.clearColor;
        card.hasShadow = YES;
        card.ignoresMouseEvents = YES;
        card.hidesOnDeactivate = NO;
        card.level = NSFloatingWindowLevel;
        card.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces |
            NSWindowCollectionBehaviorFullScreenAuxiliary | NSWindowCollectionBehaviorTransient;
        card.excludedFromWindowsMenu = YES;
    }
    NSScreen *screen = NSScreen.mainScreen;
    for (NSScreen *candidate in NSScreen.screens) {
        if (NSPointInRect(NSEvent.mouseLocation, candidate.frame)) {
            screen = candidate;
            break;
        }
    }
    if (!card.visible || card.screen != screen) {
        NSRect area = screen.visibleFrame;
        [card setFrameOrigin:NSMakePoint(NSMaxX(area) - 366, NSMinY(area) + 18)];
    }
    NSView *body = [[NSView alloc] initWithFrame:NSMakeRect(0, 0, 348, 90)];
    body.wantsLayer = YES;
    body.layer.cornerRadius = 16;
    body.layer.backgroundColor = rgb(0x151D2B).CGColor;
    body.layer.borderWidth = 1;
    body.layer.borderColor = rgb(0x354153).CGColor;
    if (busy) {
        NSProgressIndicator *spinner = [[NSProgressIndicator alloc] initWithFrame:NSMakeRect(16, 34, 22, 22)];
        spinner.style = NSProgressIndicatorStyleSpinning;
        spinner.appearance = [NSAppearance appearanceNamed:NSAppearanceNameDarkAqua];
        [spinner startAnimation:nil];
        [body addSubview:spinner];
    } else {
        NSTextField *symbol = [NSTextField labelWithString:failed ? @"!" : @"✓"];
        symbol.alignment = NSTextAlignmentCenter;
        symbol.font = [NSFont boldSystemFontOfSize:20];
        symbol.textColor = rgb(failed ? 0xFFB36B : 0x55DBA5);
        symbol.frame = NSMakeRect(12, 31, 30, 28);
        [body addSubview:symbol];
    }
    NSTextField *title = [NSTextField labelWithString:@"mihomo-lite"];
    title.font = [NSFont systemFontOfSize:12 weight:NSFontWeightSemibold];
    title.textColor = rgb(0xA7B9D2);
    title.frame = NSMakeRect(50, 59, 280, 17);
    [body addSubview:title];
    NSTextField *message = [NSTextField wrappingLabelWithString:[NSString stringWithUTF8String:text]];
    message.font = [NSFont systemFontOfSize:13 weight:NSFontWeightMedium];
    message.textColor = NSColor.whiteColor;
    message.frame = NSMakeRect(50, 7, 282, 50);
    [body addSubview:message];
    card.contentView = body;
    [card orderFrontRegardless];
    int seconds = failed ? 8 : 4;
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, seconds * NSEC_PER_SEC), dispatch_get_main_queue(), ^{
        if (generation != current) return;
        [card close];
        card = nil;
    });
}
