#import "tweed.h"
#import <notify.h>

@interface MLConfirmButton : NSButton
@end
@implementation MLConfirmButton
- (void)drawRect:(NSRect)dirty {
    BOOL primary = self.tag == NSModalResponseOK;
    [color(self.highlighted ? 0x9E9178 : primary ? 0xDEC59B : 0x403B2E) setFill];
    [[NSBezierPath bezierPathWithRoundedRect:self.bounds xRadius:8 yRadius:8] fill];
    NSAttributedString *label = line(self.title,tweedText(14),primary ? 0x26241E : 0xEEE0BF,0);
    [label drawAtPoint:NSMakePoint(NSMidX(self.bounds)-label.size.width/2,
                                   NSMidY(self.bounds)-label.size.height/2)];
}
@end

@interface MLConfirmPanel : NSPanel
@property BOOL critical;
@end
@implementation MLConfirmPanel
- (BOOL)canBecomeKeyWindow { return YES; }
- (void)answer:(NSButton *)button { [NSApp stopModalWithCode:button.tag]; }
- (void)cancelOperation:(id)sender { [NSApp stopModalWithCode:NSModalResponseCancel]; }
- (void)performClose:(id)sender { [self cancelOperation:sender]; }
@end

@interface MLConfirmBackground : NSView
@end
@implementation MLConfirmBackground
- (void)drawRect:(NSRect)dirty {
    [color(0x7A6950) setFill];
    [[NSBezierPath bezierPathWithRoundedRect:self.bounds xRadius:15 yRadius:15] fill];
    [color(0x26241E) setFill];
    [[NSBezierPath bezierPathWithRoundedRect:NSInsetRect(self.bounds,1,1) xRadius:14 yRadius:14] fill];
    drawLamp(NSHeight(self.bounds)-31, ((MLConfirmPanel *)self.window).critical ? 0xB44E39 : 0xCC9547);
    [line(@"mihomo-lite",brandFont(20),0xDEC59B,-.7) drawAtPoint:NSMakePoint(51,NSHeight(self.bounds)-44)];
}
@end

static bool tweedConfirm(bool critical, NSString *title, NSString *message) {
    NSTextField *body = [NSTextField wrappingLabelWithString:message];
    body.font = tweedText(14);
    body.textColor = color(0xCFC2A6);
    CGFloat lines = ceil([body.cell cellSizeForBounds:NSMakeRect(0,0,350,CGFLOAT_MAX)].height);
    CGFloat height = 166 + MAX(42, lines);
    NSRect frame = NSMakeRect(0,0,394,height);
    MLConfirmPanel *panel = [[MLConfirmPanel alloc] initWithContentRect:frame
        styleMask:NSWindowStyleMaskBorderless backing:NSBackingStoreBuffered defer:NO];
    panel.critical = critical;
    panel.title = title;
    panel.opaque = NO;
    panel.hidesOnDeactivate = NO;
    panel.backgroundColor = NSColor.clearColor;
    panel.hasShadow = YES;
    panel.movableByWindowBackground = YES;
    panel.contentView = [[MLConfirmBackground alloc] initWithFrame:frame];
    NSTextField *heading = [NSTextField labelWithString:title];
    heading.font = brandFont(17);
    heading.textColor = color(0xEEE0BF);
    heading.frame = NSMakeRect(20,height-84,354,25);
    [panel.contentView addSubview:heading];
    body.frame = NSMakeRect(20,73,354,height-166);
    [panel.contentView addSubview:body];
    for (int primary=0; primary<=1; primary++) {
        MLConfirmButton *button = [[MLConfirmButton alloc] initWithFrame:NSMakeRect(144+primary*120,19,110,35)];
        button.bordered = NO;
        button.title = primary ? (critical ? @"Повторить" : @"Обновить") : (critical ? @"Закрыть" : @"Позже");
        button.tag = primary ? NSModalResponseOK : NSModalResponseCancel;
        button.target = panel;
        button.action = @selector(answer:);
        if (!primary) {
            button.keyEquivalent = @"\r";
            panel.initialFirstResponder = button;
        }
        [panel.contentView addSubview:button];
    }
    [panel center];
    NSModalResponse result = [NSApp runModalForWindow:panel];
    [panel orderOut:nil];
    return result == NSModalResponseOK;
}


// The action worker waits for the response while AppKit owns the dialog.
bool ml_dialog(bool tweed, bool critical, const char *message) {
    __block bool confirmed = false;
    dispatch_sync(dispatch_get_main_queue(), ^{
        NSString *title = critical ? @"Не удалось запустить mihomo" : @"Доступна новая версия";
        NSString *body = [NSString stringWithUTF8String:message];
        [NSApp activateIgnoringOtherApps:YES];
        if (tweed) {
            confirmed = tweedConfirm(critical, title, body);
            return;
        }
        NSAlert *alert = [[NSAlert alloc] init];
        alert.messageText = title;
        alert.informativeText = body;
        [alert addButtonWithTitle:(critical ? @"Повторить" : @"Обновить")].keyEquivalent = @"";
        [alert addButtonWithTitle:(critical ? @"Закрыть" : @"Позже")].keyEquivalent = @"\r";
        confirmed = [alert runModal] == NSAlertFirstButtonReturn;
    });
    return confirmed;
}

// The controller, menu and system callbacks only enqueue work for the poller.
void ml_watch_cli(const char *name, void (*refresh)(void)) {
    int token;
    notify_register_dispatch(name, &token, dispatch_get_global_queue(QOS_CLASS_UTILITY, 0),
                             ^(int __unused tokenValue) { refresh(); });
}

void ml_watch_desktop(void (*refresh)(void)) {
    [NSWorkspace.sharedWorkspace.notificationCenter addObserverForName:NSWorkspaceDidWakeNotification
        object:nil queue:nil usingBlock:^(NSNotification *__unused note) { refresh(); }];
    [NSNotificationCenter.defaultCenter addObserverForName:NSMenuDidBeginTrackingNotification
        object:nil queue:nil usingBlock:^(NSNotification *__unused note) { refresh(); }];
}
