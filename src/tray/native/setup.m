#import "tweed.h"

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
    field.textColor=self.tweed ? color(0x36291c) : NSColor.secondaryLabelColor;
    [self.window.contentView addSubview:field];
    return field;
}
- (NSButton *)button:(NSString *)title top:(CGFloat)y check:(BOOL)check {
    NSButton *button=check ? [NSButton checkboxWithTitle:title target:nil action:nil] :
        [NSButton buttonWithTitle:title target:self action:@selector(choose:)];
    if(check) button.state=NSControlStateValueOn;
    button.frame=check ? NSMakeRect(26,428-y,348,24) : NSMakeRect(20,414-y,360,38);
    if(self.tweed) button.font=tweedText(13);
    [self.window.contentView addSubview:button];
    return button;
}
- (void)build:(NSArray *)data index:(size_t)index {
    NSWindow *win=self.window;
    win.delegate=self;
    win.title=@"mihomo-lite";
    win.releasedWhenClosed=NO;
    if(self.tweed) {
        win.appearance=[NSAppearance appearanceNamed:NSAppearanceNameAqua];
        win.backgroundColor=color(0xe8dec9);
    }
    NSTextField *heading=[self label:@"Добро пожаловать" top:22 size:23];
    heading.alignment=NSTextAlignmentCenter;
    heading.font=self.tweed ? brandFont(23) : [NSFont boldSystemFontOfSize:23];
    if(!self.tweed) heading.textColor=NSColor.labelColor;
    [self label:@"Подписка" top:76 size:13];
    self.paste=[self button:@"Вставить из буфера обмена" top:96 check:NO];
    [self label:@"Маршрутизация" top:150 size:13];
    self.preset=[[NSPopUpButton alloc] initWithFrame:NSMakeRect(23,250,354,30) pullsDown:NO];
    [self.preset addItemsWithTitles:data[0]];
    [self.preset selectItemAtIndex:index];
    self.preset.target=self;
    self.preset.action=@selector(choose:);
    if(self.tweed) self.preset.font=tweedText(13);
    [win.contentView addSubview:self.preset];
    self.details=data[1];
    self.detail=[self label:self.details[index] top:208 size:12];
    self.startup=[self button:@"Запускать при входе в систему" top:260 check:YES];
    self.connect=[self button:@"Подключаться автоматически" top:290 check:YES];
    self.status=[self label:@"Скопируйте HTTPS-ссылку на подписку." top:338 size:13];
    self.status.alignment=NSTextAlignmentCenter;
    self.start=[self button:@"Подключиться" top:390 check:NO];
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
    welcome.paste.title=saved ? @"Подписка сохранена" : ready ? @"Заменить ссылку из буфера" : @"Вставить из буфера обмена";
    welcome.paste.enabled=welcome.preset.enabled=!busy && !saved;
    welcome.startup.enabled=welcome.connect.enabled=!busy;
    welcome.start.enabled=!busy && (ready || saved);
    welcome.start.title=saved && !busy ? @"Повторить подключение" : @"Подключиться";
}
