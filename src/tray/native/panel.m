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

@interface MLPanel : NSViewController
@property BOOL showingSettings;
@property (strong) NSMutableArray<NSMenuItem *> *settingsItems;
- (void)render;
@end

@implementation MLPanel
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
    button.font = [NSFont systemFontOfSize:11 weight:NSFontWeightMedium];
    button.wantsLayer = YES;
    button.layer.cornerRadius = 9;
    button.layer.backgroundColor = rgb(0x252f41).CGColor;
    [self.view addSubview:button];
    return button;
}

- (void)activateSetting:(NSButton *)button {
    NSMenuItem *item = self.settingsItems[button.tag];
    NSMenu *menu = item.menu;
    NSInteger index = [menu indexOfItem:item];
    if (menu && index >= 0 && item.enabled) [menu performActionForItemAtIndex:index];
}

- (void)addSettings:(NSMenu *)menu to:(NSStackView *)stack {
    for (NSMenuItem *item in menu.itemArray) {
        if (item.separatorItem || item.hidden) continue;
        if (item.submenu || !item.enabled) {
            NSTextField *label = [NSTextField wrappingLabelWithString:item.title];
            label.textColor = rgb(0xa6b6cc);
            label.font = [NSFont systemFontOfSize:11 weight:NSFontWeightMedium];
            [stack addArrangedSubview:label];
            if (item.submenu) [self addSettings:item.submenu to:stack];
            continue;
        }
        NSString *title = item.state == NSControlStateValueOn ?
            [@"✓  " stringByAppendingString:item.title] : item.title;
        NSButton *button = [NSButton buttonWithTitle:title target:self action:@selector(activateSetting:)];
        button.tag = self.settingsItems.count;
        [self.settingsItems addObject:item];
        button.bordered = NO;
        button.alignment = NSTextAlignmentLeft;
        button.toolTip = item.title;
        button.wantsLayer = YES;
        button.layer.cornerRadius = 8;
        button.layer.backgroundColor = rgb(0x252f41).CGColor;
        [button.heightAnchor constraintEqualToConstant:30].active = YES;
        [stack addArrangedSubview:button];
    }
}

- (void)renderSettings {
    [self label:@"Настройки" y:301 size:18 color:rgb(0xe4ecfa)];
    [self button:@"‹  Назад" id:@"back" frame:NSMakeRect(14, 299, 68, 28)];
    NSScrollView *scroll = [[NSScrollView alloc] initWithFrame:NSMakeRect(14, 14, 312, 271)];
    scroll.drawsBackground = NO;
    scroll.hasVerticalScroller = YES;
    NSStackView *stack = [NSStackView new];
    stack.orientation = NSUserInterfaceLayoutOrientationVertical;
    stack.alignment = NSLayoutAttributeLeading;
    stack.spacing = 7;
    stack.edgeInsets = NSEdgeInsetsMake(5, 6, 5, 6);
    self.settingsItems = [NSMutableArray new];
    [self addSettings:settingsMenu to:stack];
    for (NSView *row in stack.arrangedSubviews)
        [row.widthAnchor constraintEqualToConstant:274].active = YES;
    NSSize size = stack.fittingSize;
    stack.frame = NSMakeRect(0, 0, scroll.contentSize.width, size.height);
    scroll.documentView = stack;
    [scroll.contentView scrollToPoint:NSMakePoint(0, MAX(0, size.height - scroll.contentSize.height))];
    [self.view addSubview:scroll];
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
    NSNumber *delay = state[@"delays"][server];
    NSString *detail = delay.integerValue > 0 ?
        [NSString stringWithFormat:@"%@  ·  %@ мс", server, delay] : server;
    if (!detail.length) detail = running ? @"Нет данных о сервере" : @"Нажмите для подключения";
    if (state[@"error"] != NSNull.null) detail = state[@"error"];
    [self label:detail y:138 size:12 color:muted];

    NSPopUpButton *nodes = [[NSPopUpButton alloc] initWithFrame:NSMakeRect(17, 94, 306, 30) pullsDown:NO];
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
    mode.frame = NSMakeRect(18, 58, 304, 28);
    mode.segmentDistribution = NSSegmentDistributionFillProportionally;
    NSUInteger index = [@[@"rule", @"global", @"direct"] indexOfObject:state[@"mode"]];
    mode.selectedSegment = ready && index != NSNotFound ? (NSInteger)index : -1;
    mode.enabled = ready;
    [self.view addSubview:mode];
    [self button:@"Настройки" id:@"settings" frame:NSMakeRect(12, 9, 154, 42)];
    NSButton *routing = [self button:@"Настройка\nмаршрутизации" id:@"ui"
                               frame:NSMakeRect(174, 9, 154, 42)];
    routing.cell.wraps = YES;
    routing.enabled = ready;
}
@end

void ml_settings(void *menu) {
    settingsMenu = (__bridge NSMenu *)menu;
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
        popover.contentViewController = [MLPanel new];
    }
    MLPanel *panel = (MLPanel *)popover.contentViewController;
    panel.showingSettings = NO;
    [panel render];
    [popover showRelativeToRect:anchor.bounds ofView:anchor preferredEdge:NSMinYEdge];
}
