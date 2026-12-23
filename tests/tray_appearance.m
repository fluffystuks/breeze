// Standalone AppKit smoke test. Run with no arguments for the offscreen menu test.
// An optional output directory also exports the four preview PNGs.
#import "../src/tray/native/toast.m"
#import "../src/tray/native/tweed.m"

static NSDictionary *row(NSString *key, NSString *title, NSString *value, NSArray *children) {
    BOOL enabled = ![key isEqual:@"separator"] && ![key isEqual:@"hdr"];
    return @{@"id":key, @"title":title, @"value":value, @"children":children,
             @"enabled":@(enabled), @"checked":@([key isEqual:@"vpn_off"])};
}

static void capture(NSView *view, NSString *dir, NSString *name) {
    [view displayIfNeeded];
    NSSize size = view.bounds.size;
    NSBitmapImageRep *image = [[NSBitmapImageRep alloc] initWithBitmapDataPlanes:NULL
        pixelsWide:size.width*2 pixelsHigh:size.height*2 bitsPerSample:8 samplesPerPixel:4
        hasAlpha:YES isPlanar:NO colorSpaceName:NSCalibratedRGBColorSpace bytesPerRow:0 bitsPerPixel:0];
    image.size = size;
    [view cacheDisplayInRect:view.bounds toBitmapImageRep:image];
    NSData *png = [image representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
    BOOL written = [png writeToFile:[dir stringByAppendingPathComponent:name] atomically:YES];
    NSCAssert(written, @"Cannot write %@", name);
}

static void ignoreInput(int input) { (void)input; }
static int toastChoice;
static void recordChoice(int input) { toastChoice = input; }
static unsigned trayAppearanceChanges;
static void trayAppearanceChangedForTest(void) { trayAppearanceChanges++; }

static void settleAppearance(void) {
    [[NSRunLoop currentRunLoop] runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.3]];
}

static void checkTrayAppearance(void) {
    NSAppearance *original = NSApp.appearance;
    NSAppearance *light = [NSAppearance appearanceNamed:NSAppearanceNameAqua];
    NSAppearance *dark = [NSAppearance appearanceNamed:NSAppearanceNameDarkAqua];
    NSApp.appearance = dark;

    NSStatusItem *item = [NSStatusBar.systemStatusBar statusItemWithLength:NSVariableStatusItemLength];
    item.button.appearance = light;
    ml_tray_watch_appearance((__bridge const void *)item, trayAppearanceChangedForTest);
    NSCAssert(!ml_tray_dark_appearance(), @"The light button must override the dark application");
    NSCAssert(trayAppearanceChanges == 1, @"Refresh the icon when observation starts");

    for (int i = 0; i < 20; ++i) {
        item.button.appearance = dark;
        item.button.appearance = light;
    }
    settleAppearance();
    NSCAssert(trayAppearanceChanges == 1, @"Ignore transient appearance changes during layout");

    item.button.appearance = dark;
    settleAppearance();
    NSCAssert(ml_tray_dark_appearance(), @"Use the button's new appearance");
    NSCAssert(trayAppearanceChanges == 2, @"Refresh the icon after an appearance change");

    item.button.appearance = light;
    ml_tray_stop_watching_appearance();
    settleAppearance();
    NSCAssert(trayAppearanceChanges == 2, @"Stop refreshing after removing the observer");
    [NSStatusBar.systemStatusBar removeStatusItem:item];
    NSApp.appearance = original;
}

static NSString *selected;
static void action(const char *key) { selected = @(key); }
static void key(unsigned short code) {
    [rootMenu keyDown:[NSEvent keyEventWithType:NSEventTypeKeyDown location:NSZeroPoint
        modifierFlags:0 timestamp:0 windowNumber:rootMenu.windowNumber context:nil
        characters:@"" charactersIgnoringModifiers:@"" isARepeat:NO keyCode:code]];
}

int main(int argc, char **argv) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
        [NSApp finishLaunching];
        checkTrayAppearance();
        for (int tag = 3; tag <= 5; tag++) {
            ml_toast("Подтверждение", "VPN может ненадолго отключиться.", "VPN",
                     0xcc9547, 0xdbb276, 1, 0, tag == 5, tag, recordChoice);
            NSCAssert((tag == 5 ? toast.level > NSPopUpMenuWindowLevel : toast.level == NSStatusWindowLevel) && !toast.hidesOnDeactivate, @"Floating toast");
            NSCAssert(toast.contentView.subviews.count == 2, @"Expected two actions");
            NSButton *cancel = (NSButton *)toast.contentView.subviews.firstObject;
            NSButton *confirm = (NSButton *)toast.contentView.subviews.lastObject;
            NSCAssert([cancel.title isEqual:(tag == 3 ? @"Попозже" : @"Отмена")], @"Cancel label");
            NSCAssert([confirm.title isEqual:(tag == 3 ? @"Обновить сейчас" : @"Переключить")], @"Action label");
            [confirm performClick:nil];
            NSCAssert(toastChoice == tag, @"Wrong action");
            [cancel performClick:nil];
            NSCAssert(toastChoice == 0, @"Cancel must dismiss");
            ml_hide_toast();
        }
        NSString *out = argc > 1 ? @(argv[1]) : nil;
        for (int i=0; out && i<3; i++) {
            NSApp.appearance = [NSAppearance appearanceNamed:i==0?NSAppearanceNameAqua:NSAppearanceNameDarkAqua];
            ml_toast("Подключено","Нидерланды · 32 мс","ON",0x7cac65,0x9aba7a,1,0,i==2,0,ignoreInput);
            capture(toast.contentView,out,[NSString stringWithFormat:@"notify%d.png",i]);
            ml_hide_toast();
        }
        NSMutableArray *servers = [NSMutableArray new];
        for (int i=0; i<100; i++) {
            [servers addObject:row([NSString stringWithFormat:@"node:%d",i],
                @"Очень длинное название сервера, которое не помещается в одну строку",@"",@[])];
        }
        NSDictionary *sep = row(@"separator",@"",@"",@[]);
        NSArray *rows = @[
            row(@"hdr",@"Нидерланды · Hysteria 2",@"ON",@[]),sep,
            row(@"vpn_off",@"VPN",@"",@[]),row(@"mode:direct",@"Приостановить VPN",@"",@[]),sep,
            row(@"",@"Сменить сервер",@"",servers),
            row(@"",@"Режим",@"По правилам",@[row(@"mode:rule",@"По правилам",@"",@[])]),sep,
            row(@"ui",@"Веб-панель VPN",@"",@[]),row(@"update_sub",@"Обновить подписку",@"",@[]),
            row(@"",@"Настройки",@"",@[row(@"",@"Интерфейс трея",@"",@[])]),sep,
            row(@"quit",@"Закрыть трей",@"",@[])
        ];
        invoke = action;
        NSHashTable *windows = [NSHashTable weakObjectsHashTable];
        NSHashTable *lists = [NSHashTable weakObjectsHashTable];
        for (int i=0; i<101; i++) @autoreleasepool {
            @autoreleasepool { [[NSRunLoop currentRunLoop] runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.005]]; }

            NSRect work = NSMakeRect(i%2?-1200:0,0,1200,800);
            NSRect anchor = NSMakeRect(i%2?-40:20,800,20,22);
            rootMenu = [[MLMenu alloc] initRows:rows anchor:anchor work:work submenu:NO];
            [rootMenu orderFrontRegardless];
            if (!i && out) capture(rootMenu.contentView,out,@"menu.png");
            key(125);
            NSCAssert([rootMenu.selection.entry[@"id"] isEqual:@"vpn_off"],@"Skip disabled header");
            MLRow *button=rootMenu.selection;
            MLRow *serversRow=rootMenu.list.subviews[5];
            [serversRow mouseEntered:[NSEvent new]];
            [button mouseExited:[NSEvent new]];
            NSCAssert(serversRow.hot && !rootMenu.child, @"Hover must only highlight");
            [serversRow mouseExited:[NSEvent new]];
            NSCAssert(!serversRow.hot && !rootMenu.selection, @"Stale hover");
            [serversRow mouseEntered:[NSEvent new]];
            if (i%2) {
                [rootMenu open:serversRow];
                MLMenu *popup=rootMenu.child;
                [serversRow mouseExited:[NSEvent new]];
                MLRow *settings=rootMenu.list.subviews[10];
                [settings mouseEntered:[NSEvent new]];
                NSCAssert(settings.hot && popup && rootMenu.child==popup, @"Hover closed server list");
                [rootMenu open:settings];
                NSCAssert(rootMenu.child && rootMenu.child!=popup, @"Click must switch submenu");
                [rootMenu open:settings];
                NSCAssert(!rootMenu.child, @"Second click closes settings");
                [rootMenu open:serversRow];
                [rootMenu open:serversRow];
                NSCAssert(!rootMenu.child, @"Second click closes servers");
                [rootMenu open:serversRow];
                key(125);
            } else {
                key(124);
            }
            NSCAssert(rootMenu.child && NSContainsRect(work,rootMenu.frame) &&
                      NSContainsRect(work,rootMenu.child.frame), @"Popup outside work area");
            [windows addObject:rootMenu]; [windows addObject:rootMenu.child];
            [lists addObject:rootMenu.list]; [lists addObject:rootMenu.child.list];
            key(126);
            NSCAssert([rootMenu.child.selection.entry[@"id"] isEqual:@"node:99"],@"Wrap to last server");
            if (i%2) {
                selected = nil;
                key(36);
                NSCAssert([selected isEqual:@"node:99"],@"Wrong action");
                NSCAssert(rootMenu.child, @"Selection should keep menu open");
                if (i==1) {
                    NSData *json=[NSJSONSerialization dataWithJSONObject:rows options:0 error:nil];
                    ml_refresh_tweed([[NSString alloc] initWithData:json encoding:NSUTF8StringEncoding].UTF8String);
                    NSCAssert([rootMenu.child.selection.entry[@"id"] isEqual:@"node:99"],@"Lost selection");
                }
                key(53);
            } else {
                key(123);
                NSCAssert(!rootMenu.child, @"Left closes submenu");
                key(53);
            }
            NSCAssert(!rootMenu, @"Root menu not closed");
        }
        [[NSRunLoop currentRunLoop] runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.05]];
        NSLog(@"After 101 cycles: %lu windows, %lu lists", windows.allObjects.count, lists.allObjects.count);
        NSCAssert(windows.allObjects.count<=1 && !lists.allObjects.count, @"Retained views");
        for (NSWindow *w in windows) NSCAssert(!w.visible, @"Popup still visible");
    }
}
