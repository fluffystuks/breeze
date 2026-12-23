#import "tweed.h"

static void setupBox(NSRect bounds, unsigned fill, unsigned edge) {
    NSBezierPath *path=[NSBezierPath bezierPathWithRoundedRect:NSInsetRect(bounds,.5,.5) xRadius:8 yRadius:8];
    [color(fill) setFill]; [path fill];
    [color(edge) setStroke]; [path stroke];
}

@interface MLSetupButton : NSButton
@property BOOL toggle, primary;
@end
@implementation MLSetupButton
- (void)drawRect:(NSRect)dirty {
    BOOL on=self.state==NSControlStateValueOn;
    unsigned ink=self.enabled ? 0xEEE0BF : 0xA99B80;
    if(self.toggle) {
        CGFloat x=NSWidth(self.bounds)-32;
        unsigned track=on ? 0xA6BC88 : 0x514A39;
        setupBox(NSMakeRect(x,3,32,18),track,track);
        [color(on ? 0x26241E : 0xDED0AD) setFill];
        [[NSBezierPath bezierPathWithOvalInRect:NSMakeRect(x+(on ? 17 : 3),5,14,14)] fill];
    } else {
        unsigned fill=self.primary ? (self.enabled ? 0xD8BE8B : 0x85765B) : 0x353229;
        if(self.primary) ink=0x302A20;
        setupBox(self.bounds,self.highlighted ? 0xB99D6C : fill,self.primary ? fill : 0x60543D);
    }
    NSAttributedString *title=line(self.title,tweedText(14),ink,0);
    [title drawAtPoint:NSMakePoint(self.toggle ? 0 : round((NSWidth(self.bounds)-title.size.width)/2),
                                  round((NSHeight(self.bounds)-title.size.height)/2))];
}
@end

@interface MLSetupPreset : NSPopUpButton
@end
@implementation MLSetupPreset
- (void)drawRect:(NSRect)dirty {
    setupBox(self.bounds,0x353229,0x60543D);
    [line(self.titleOfSelectedItem ?: @"",tweedText(14),0xEEE0BF,0) drawAtPoint:NSMakePoint(13,9)];
    [line(@"⌄",tweedText(17),0xD8BE8B,0) drawAtPoint:NSMakePoint(320,5)];
}
@end

typedef void (*SetupAction)(int, size_t, bool, bool);
@interface MLSetup : NSWindowController <NSWindowDelegate>
@property SetupAction callback;
@property(strong) NSPopUpButton *preset;
@property(strong) NSButton *paste, *start, *startup, *connect;
@property(strong) NSTextField *status, *detail;
@property(copy) NSArray *details;
@property BOOL tweed;
@end

static MLSetup *welcome;

@implementation MLSetup
- (void)windowWillClose:(NSNotification *)note {
    self.callback(0,0,false,false);
    welcome=nil;
}
- (void)choose:(NSControl *)sender {
    if(sender==self.preset) {
        self.detail.stringValue=self.details[self.preset.indexOfSelectedItem];
        return;
    }
    self.callback(sender==self.paste ? 1 : 2,self.preset.indexOfSelectedItem,
                  self.startup.state==NSControlStateValueOn,self.connect.state==NSControlStateValueOn);
}
- (NSTextField *)label:(NSString *)text top:(CGFloat)y size:(CGFloat)size {
    NSTextField *field=[NSTextField wrappingLabelWithString:text];
    field.frame=NSMakeRect(26,414-y,348,38);
    field.font=self.tweed ? tweedText(size) : [NSFont systemFontOfSize:size];
    field.textColor=self.tweed ? color(0xB6AA90) : NSColor.secondaryLabelColor;
    [self.window.contentView addSubview:field];
    return field;
}
- (NSButton *)button:(NSString *)title top:(CGFloat)y check:(BOOL)check {
    if(self.tweed) {
        MLSetupButton *b=[[MLSetupButton alloc] initWithFrame:NSMakeRect(26,check ? 428-y : 414-y,348,check ? 24 : 38)];
        b.toggle=check;
        b.primary=!check && self.paste!=nil;
        if(check) [b setButtonType:NSButtonTypeSwitch];
        else { b.target=self; b.action=@selector(choose:); }
        b.bordered=NO;
        b.title=title;
        [self.window.contentView addSubview:b];
        return b;
    }
    NSButton *button=check ? [NSButton checkboxWithTitle:title target:nil action:nil] :
        [NSButton buttonWithTitle:title target:self action:@selector(choose:)];
    button.frame=check ? NSMakeRect(26,428-y,348,24) : NSMakeRect(20,414-y,360,38);
    [self.window.contentView addSubview:button];
    return button;
}
- (void)build:(NSArray *)data index:(size_t)index {
    NSWindow *win=self.window;
    win.delegate=self;
    win.title=@"mihomo-lite";
    win.releasedWhenClosed=NO;
    if(self.tweed) {
        win.appearance=[NSAppearance appearanceNamed:NSAppearanceNameDarkAqua];
        win.titlebarAppearsTransparent=YES;
        win.titleVisibility=NSWindowTitleHidden;
        win.backgroundColor=color(0x26241E);
    }
    NSTextField *heading=[self label:@"Добро пожаловать" top:22 size:23];
    if(self.tweed) {
        heading.stringValue=@"mihomo-lite";
        heading.textColor=color(0xDEC59B);
        [self label:@"Настройка VPN" top:46 size:13];
    } else heading.alignment=NSTextAlignmentCenter;
    heading.font=self.tweed ? brandFont(23) : [NSFont boldSystemFontOfSize:23];
    if(!self.tweed) heading.textColor=NSColor.labelColor;
    [self label:@"Подписка" top:76 size:13];
    self.paste=[self button:@"Вставить ссылку из буфера" top:96 check:NO];
    [self label:@"Маршрутизация" top:150 size:13];
    self.preset=self.tweed ? [[MLSetupPreset alloc] initWithFrame:NSMakeRect(26,246,348,36) pullsDown:NO] : [[NSPopUpButton alloc] initWithFrame:NSMakeRect(23,250,354,30) pullsDown:NO];
    [self.preset addItemsWithTitles:data[0]];
    [self.preset selectItemAtIndex:index];
    self.preset.target=self;
    self.preset.action=@selector(choose:);
    if(self.tweed) self.preset.bordered=NO;
    [win.contentView addSubview:self.preset];
    self.details=data[1];
    self.detail=[self label:self.details[index] top:208 size:12];
    self.startup=[self button:@"Запускать трей при входе в систему" top:260 check:YES];
    self.startup.state=NSControlStateValueOn;
    self.connect=[self button:@"Включать VPN при запуске трея" top:290 check:YES];
    self.status=[self label:@"Вставьте HTTPS-ссылку на подписку." top:338 size:13];
    self.status.alignment=NSTextAlignmentCenter;
    self.start=[self button:@"Сохранить профиль" top:390 check:NO];
    self.start.keyEquivalent=@"\r";
    self.start.enabled=NO;
    [win center];
}
@end

void ml_setup_show(bool tweed,size_t index,const char *json,SetupAction callback) {
    if(!welcome) {
        NSWindow *win=[[NSWindow alloc] initWithContentRect:NSMakeRect(0,0,400,452)
            styleMask:NSWindowStyleMaskTitled|NSWindowStyleMaskClosable|NSWindowStyleMaskMiniaturizable
            backing:NSBackingStoreBuffered defer:NO];
        welcome=[[MLSetup alloc] initWithWindow:win];
        welcome.callback=callback;
        welcome.tweed=tweed;
        NSData *bytes=[NSData dataWithBytes:json length:strlen(json)];
        [welcome build:[NSJSONSerialization JSONObjectWithData:bytes options:0 error:nil] index:index];
    }
    [NSApp activateIgnoringOtherApps:YES];
    [welcome.window makeKeyAndOrderFront:nil];
}
void ml_setup_close(void) { [welcome.window close]; }
void ml_setup_update(const char *text,bool busy,bool ready,bool saved) {
    welcome.status.stringValue=[NSString stringWithUTF8String:text];
    welcome.paste.title=saved ? @"Подписка сохранена" : @"Вставить ссылку из буфера";
    welcome.paste.enabled=welcome.preset.enabled=!busy && !saved;
    welcome.startup.enabled=welcome.connect.enabled=!busy;
    welcome.start.enabled=!busy && (ready || saved);
    welcome.start.title=saved && !busy ? @"Сохранить настройки" : @"Сохранить профиль";
}
