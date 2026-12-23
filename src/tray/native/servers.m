#import "tweed.h"

@interface MLServerRow : NSTableRowView
@end

@implementation MLServerRow
- (void)drawSelectionInRect:(NSRect)dirty {
    if (self.selectionHighlightStyle == NSTableViewSelectionHighlightStyleNone) return;
    [color(self.emphasized ? 0x49412F : 0x403B2E) setFill];
    [[NSBezierPath bezierPathWithRoundedRect:NSInsetRect(self.bounds,2,0) xRadius:5 yRadius:5] fill];
    [color(0xB9A375) setFill];
    NSRectFill(NSMakeRect(3,5,3,NSHeight(self.bounds)-10));
}
@end

@interface MLPickerButton : NSButton
@property BOOL active;
@end
@implementation MLPickerButton
- (void)drawRect:(NSRect)dirty {
    BOOL tab=self.tag>=11, primary=self.tag==5;
    NSRect b=self.bounds;
    if(tab) {
        [color(self.active ? 0xC5A674 : 0x514A39) setFill];
        NSRectFill(NSMakeRect(0,0,b.size.width,self.active ? 2 : 1));
    } else {
        NSBezierPath *path=[NSBezierPath bezierPathWithRoundedRect:NSInsetRect(b,.5,.5) xRadius:7 yRadius:7];
        [color(primary ? (self.highlighted ? 0xE5CC98 : self.enabled ? 0xD8BE8B : 0x85765B)
                       : (self.highlighted ? 0x49412F : 0x353229)) setFill];
        [path fill];
        [color(0x544C39) setStroke];
        [path stroke];
    }
    NSMutableParagraphStyle *style=[NSMutableParagraphStyle new];
    style.alignment=NSTextAlignmentCenter;
    style.lineBreakMode=NSLineBreakByTruncatingTail;
    NSColor *ink=color(primary ? 0x302A20 : (!self.enabled || (tab && !self.active)) ? 0xA69A80 : 0xEEE0BF);
    [self.title drawInRect:NSInsetRect(b,5,(b.size.height-20)/2) withAttributes:@{
        NSFontAttributeName:self.font,NSForegroundColorAttributeName:ink,NSParagraphStyleAttributeName:style}];
}
@end

// Keep AppKit's text editing, clear button and keyboard navigation.
@interface MLPickerSearchCell : NSSearchFieldCell
@end
@implementation MLPickerSearchCell
- (void)drawWithFrame:(NSRect)frame inView:(NSView *)view {
    [self drawInteriorWithFrame:frame inView:view];
}
@end

@interface MLPickerSearch : NSSearchField
@end
@implementation MLPickerSearch
+ (Class)cellClass { return MLPickerSearchCell.class; }
- (void)drawRect:(NSRect)dirty {
    BOOL editing=self.currentEditor!=nil;
    NSBezierPath *box=[NSBezierPath bezierPathWithRoundedRect:NSInsetRect(self.bounds,.5,.5) xRadius:8 yRadius:8];
    [color(0x1E1D18) setFill];
    [box fill];
    [color(editing ? 0xB99D6C : 0x544C39) setStroke];
    [box stroke];
    [super drawRect:dirty];
}
@end

@interface MLPickerFilter : NSButton
@end
@implementation MLPickerFilter
- (void)drawRect:(NSRect)dirty {
    BOOL on=self.state==NSControlStateValueOn, toggle=self.tag==3;
    NSRect b=self.bounds;
    NSRect box=toggle ? NSMakeRect(3,8,28,16) : NSInsetRect(b,1,1);
    NSBezierPath *path=[NSBezierPath bezierPathWithRoundedRect:box xRadius:8 yRadius:8];
    [color(self.highlighted ? 0x66573E : on ? (toggle ? 0xA6BC88 : 0xD8BE8B) : 0x353229) setFill];
    [path fill];
    if(toggle) {
        [color(on ? 0x26241E : 0xB6AA90) setFill];
        [[NSBezierPath bezierPathWithOvalInRect:NSMakeRect(on ? 17 : 5,10,12,12)] fill];
    }
    NSAttributedString *text=line(self.title,tweedText(12),toggle ? 0xEEE0BF : on && !self.highlighted ? 0x302A20 : 0xCDBF9F,0);
    [text drawAtPoint:NSMakePoint(toggle ? 38 : round((NSWidth(b)-text.size.width)/2),round((NSHeight(b)-text.size.height)/2))];
}
@end

@interface MLPickerHeader : NSView
@property BOOL on;
@end
@implementation MLPickerHeader
- (BOOL)isFlipped { return YES; }
- (void)drawRect:(NSRect)dirty {
    drawLamp(28,self.on ? 0x7CAC65 : 0x766C57);
    [line(@"mihomo-lite",brandFont(19),0xDEC59B,-.5) drawAtPoint:NSMakePoint(56,3)];
    [line(self.on ? @"ON" : @"OFF",tweedStatus(),self.on ? 0xA6BC88 : 0xB6AA90,1)
        drawAtPoint:NSMakePoint(407,21)];
}
@end

@interface MLServers : NSWindowController <NSWindowDelegate,NSTableViewDataSource,NSTableViewDelegate,NSSearchFieldDelegate>
@property(strong) NSTableView *list;
@property(strong) NSSearchField *search;
@property(strong) NSTextField *status;
@property(copy) NSArray<NSDictionary *> *rows;
@property BOOL tweed;
@property BOOL updating;
@property(strong) MLPickerHeader *header;
@property(strong) NSTextField *current;
@end

static MLServers *picker;
static void (*sendAction)(int,int,const char *);

static NSImage *probeIcon(void) {
    static NSImage *icon;
    if (!icon) {
        icon=[NSImage imageWithSize:NSMakeSize(16,16) flipped:YES drawingHandler:^BOOL(NSRect __unused bounds) {
            NSPoint points[]={{10,1},{3,9},{8,9},{6,15},{13,7},{8,7}};
            NSBezierPath *path=[NSBezierPath bezierPath];
            [path appendBezierPathWithPoints:points count:6];
            [path closePath];
            path.lineJoinStyle=NSLineJoinStyleRound;
            path.lineWidth=1.4;
            [NSColor.blackColor setStroke];
            [path stroke];
            return YES;
        }];
        icon.template=YES;
    }
    return icon;
}

@implementation MLServers
- (void)windowWillClose:(NSNotification *)notification {
    sendAction(0,0,"");
    picker=nil;
}
- (NSInteger)numberOfRowsInTableView:(NSTableView *)tableView { return self.rows.count; }
- (NSTableRowView *)tableView:(NSTableView *)tableView rowViewForRow:(NSInteger)i {
    if (!self.tweed) return nil;
    MLServerRow *row=[tableView makeViewWithIdentifier:@"tweedServerRow" owner:self];
    if (!row) {
        row=[[MLServerRow alloc] initWithFrame:NSZeroRect];
        row.identifier=@"tweedServerRow";
    }
    return row;
}
- (NSView *)tableView:(NSTableView *)tableView viewForTableColumn:(NSTableColumn *)col row:(NSInteger)i {
    NSDictionary *row=self.rows[i];
    if ([col.identifier isEqual:@"favorite"]) {
        BOOL marked=[row[@"favorite"] boolValue];
        NSButton *star=[NSButton buttonWithTitle:marked ? @"★" : @"☆"
            target:self action:@selector(toggleFavorite:)];
        star.bordered=NO;
        star.font=[NSFont systemFontOfSize:18];
        star.toolTip=marked ? @"Убрать из избранного" : @"Добавить в избранное";
        star.accessibilityLabel=[NSString stringWithFormat:@"%@ — %@",star.toolTip,row[@"label"]];
        if (self.tweed) star.contentTintColor=color(marked ? 0xEFC16E : 0xB6AA90);
        return star;
    }
    if ([col.identifier isEqual:@"probe"]) {
        if (![row[@"probe"] boolValue]) return nil;
        NSButton *bolt=[NSButton buttonWithImage:probeIcon() target:self action:@selector(probeServer:)];
        bolt.bordered=NO;
        bolt.contentTintColor=self.tweed ? color([row[@"checking"] boolValue] ? 0xE3BD78 : 0xA99B80) : NSColor.secondaryLabelColor;
        bolt.toolTip=@"Проверить задержку сервера";
        bolt.accessibilityLabel=[NSString stringWithFormat:@"%@ — %@",bolt.toolTip,row[@"label"]];
        return bolt;
    }
    BOOL ping=[col.identifier isEqual:@"ping"];
    BOOL offline=[row[@"ms"] isEqual:@0];
    NSTextField *field=[NSTextField labelWithString:row[ping ? @"ping" : @"label"]];
    field.lineBreakMode=NSLineBreakByTruncatingTail;
    field.toolTip=offline ? @"Сервер недоступен" : row[@"label"];
    if (self.tweed) {
        field.font=tweedText(ping ? 12 : 14);
        field.textColor=color(ping ? 0xC4B799 : 0xEEE0BF);
    }
    if (ping) {
        field.alignment=NSTextAlignmentRight;
        if (self.tweed && [row[@"ms"] isKindOfClass:NSNumber.class] && !offline) {
            NSInteger ms=[row[@"ms"] integerValue];
            field.textColor=color(ms<100 ? 0xA6BC88 : ms>180 ? 0xCF9978 : 0xC4B799);
        }
    } else {
        if ([row[@"current"] boolValue]) {
            NSMutableAttributedString *title=[field.attributedStringValue mutableCopy];
            [title appendAttributedString:line(@"   ●", [NSFont systemFontOfSize:9],0x9ABA7A,0)];
            field.attributedStringValue=title;
        }
        if (offline) field.alphaValue=.5;
    }
    [field sizeToFit];
    field.frame=NSMakeRect(0,(tableView.rowHeight-field.frame.size.height)/2,col.width,field.frame.size.height);
    field.autoresizingMask=NSViewWidthSizable|NSViewMinYMargin|NSViewMaxYMargin;
    NSView *cell=[[NSView alloc] initWithFrame:NSMakeRect(0,0,col.width,tableView.rowHeight)];
    NSString *protocol=row[@"protocol"];
    if(!ping && protocol.length) {
        [field setFrameOrigin:NSMakePoint(0,18)];
        NSTextField *detail=[NSTextField labelWithString:protocol];
        detail.font=self.tweed ? tweedText(11) : [NSFont systemFontOfSize:11];
        detail.textColor=self.tweed ? color(0xA99B80) : NSColor.secondaryLabelColor;
        detail.frame=NSMakeRect(0,2,col.width,16);
        detail.alphaValue=field.alphaValue;
        [cell addSubview:detail];
    }
    [cell addSubview:field];
    return cell;
}
- (void)probeServer:(NSButton *)sender {
    NSInteger row=[self.list rowForView:sender];
    if (row>=0) sendAction(10,(int)row,"");
}
- (void)toggleFavorite:(NSButton *)sender {
    NSInteger row=[self.list rowForView:sender];
    if (row>=0) sendAction(4,(int)row,"");
}
- (void)controlTextDidChange:(NSNotification *)note {
    sendAction(1,0,self.search.stringValue.UTF8String);
}
- (BOOL)tableView:(NSTableView *)tableView shouldSelectRow:(NSInteger)row {
    if (NSApp.currentEvent.type==NSEventTypeLeftMouseDown &&
        (tableView.clickedColumn==0 || tableView.clickedColumn==3)) return NO;
    return ![self.rows[row][@"ms"] isEqual:@0];
}
- (void)tableViewSelectionDidChange:(NSNotification *)note {
    if (!self.updating && self.list.selectedRow>=0) sendAction(8,(int)self.list.selectedRow,"");
}
- (void)performChoice:(NSControl *)sender {
    NSInteger tag=sender.tag;
    if(self.tweed && tag>=20 && tag<=22) {
        for(NSInteger i=20;i<=22;i++) {
            NSButton *choice=[self.window.contentView viewWithTag:i];
            choice.state=i==tag;
            choice.needsDisplay=YES;
        }
        sendAction(2,(int)tag-20,"");
        return;
    }
    NSInteger row=tag==2 ? [(NSPopUpButton *)sender indexOfSelectedItem] :
        tag==3 ? [(NSButton *)sender state] : self.list.selectedRow;
    sendAction((int)tag,(int)row,"");
    if (tag>=11) [self.list scrollPoint:NSZeroPoint];
    if (tag==7 && self.list.selectedRow>=0) [self.list scrollRowToVisible:self.list.selectedRow];
}
- (NSTextField *)label:(NSString *)title frame:(NSRect)rect {
    NSTextField *field=[NSTextField labelWithString:title];
    field.frame=rect;
    field.lineBreakMode=NSLineBreakByTruncatingTail;
    field.font=self.tweed ? tweedText(12) : [NSFont systemFontOfSize:12];
    field.textColor=self.tweed ? color(0xB6AA90) : NSColor.secondaryLabelColor;
    [self.window.contentView addSubview:field];
    return field;
}
- (void)button:(NSString *)title tag:(NSInteger)tag frame:(NSRect)frame {
    NSButton *button=self.tweed ? [[MLPickerButton alloc] initWithFrame:frame] : [NSButton buttonWithTitle:title target:nil action:nil];
    button.title=title;
    if(self.tweed) button.bordered=NO;
    if(tag==5) button.keyEquivalent=@"\r";
    [self add:button tag:tag frame:frame];
}
- (void)add:(NSControl *)control tag:(NSInteger)tag frame:(NSRect)frame {
    control.frame=frame;
    control.tag=tag;
    control.target=self;
    control.action=@selector(performChoice:);
    if(self.tweed) control.font=tweedText(13);
    [self.window.contentView addSubview:control];
}
- (instancetype)initWithTheme:(BOOL)tweed {
    NSWindow *win=[[NSWindow alloc] initWithContentRect:NSMakeRect(0,0,460,664)
        styleMask:NSWindowStyleMaskTitled|NSWindowStyleMaskClosable|NSWindowStyleMaskMiniaturizable
        backing:NSBackingStoreBuffered defer:NO];
    self=[super initWithWindow:win];
    if(!self) return nil;
    self.tweed=tweed;
    win.delegate=self;
    win.title=@"Выбор сервера";
    win.releasedWhenClosed=NO;
    if(tweed){
        win.appearance=[NSAppearance appearanceNamed:NSAppearanceNameDarkAqua];
        win.titlebarAppearsTransparent=YES;
        win.backgroundColor=color(0x26241E);
        win.contentView.wantsLayer=YES;
        win.contentView.layer.backgroundColor=win.backgroundColor.CGColor;
    }
    if(tweed) {
        self.header=[[MLPickerHeader alloc] initWithFrame:NSMakeRect(0,608,460,56)];
        [win.contentView addSubview:self.header];
    } else {
        [self label:@"mihomo-lite" frame:NSMakeRect(16,635,300,24)].font=[NSFont boldSystemFontOfSize:18];
    }
    self.current=[self label:@"" frame:NSMakeRect(tweed ? 55 : 16,613,345,20)];
    self.search=tweed ? [[MLPickerSearch alloc] initWithFrame:NSMakeRect(17,566,426,36)]
                      : [[NSSearchField alloc] initWithFrame:NSMakeRect(17,565,426,34)];
    self.search.placeholderString=@"Поиск сервера или страны";
    if(tweed) {
        self.search.font=tweedText(14);
        self.search.textColor=color(0xEEE0BF);
        self.search.focusRingType=NSFocusRingTypeNone;

        self.search.placeholderAttributedString=line(self.search.placeholderString,tweedText(14),0xA99B80,0);
    }
    self.search.delegate=self;
    [win.contentView addSubview:self.search];
    if(tweed) {
        NSArray *labels=@[@"Задержка",@"А–Я",@"★ Сначала",@"Скрыть недоступные"];
        NSArray *hints=@[@"По задержке",@"По названию",@"Избранные сначала",@"Скрыть недоступные"];
        CGFloat edges[]={16,98,148,239,444};
        for(NSInteger i=0;i<4;i++) {
            MLPickerFilter *button=[[MLPickerFilter alloc] initWithFrame:NSZeroRect];
            [button setButtonType:i==3 ? NSButtonTypeSwitch : NSButtonTypeRadio];
            button.bordered=NO;
            button.title=labels[i];
            button.toolTip=hints[i];
            [button setAccessibilityLabel:hints[i]];
            button.state=i==0 || i==3;
            CGFloat x=edges[i]+(i==3 ? 17 : 0);
            [self add:button tag:i==3 ? 3 : 20+i frame:NSMakeRect(x,524,edges[i+1]-x,32)];
        }
    } else {
        NSPopUpButton *sort=[[NSPopUpButton alloc] initWithFrame:NSZeroRect pullsDown:NO];
        [sort addItemsWithTitles:@[@"По задержке",@"По названию",@"Избранные сначала"]];
        [self add:sort tag:2 frame:NSMakeRect(14,523,195,30)];
        NSButton *hide=[NSButton checkboxWithTitle:@"Скрыть недоступные" target:nil action:nil];
        hide.state=NSControlStateValueOn;
        [self add:hide tag:3 frame:NSMakeRect(260,527,185,24)];
    }
    [self button:@"" tag:11 frame:NSMakeRect(17,485,155,33)];
    [self button:@"" tag:12 frame:NSMakeRect(172,485,145,33)];
    [self label:@"СЕРВЕР" frame:NSMakeRect(51,458,200,18)];
    NSScrollView *scroll=[[NSScrollView alloc] initWithFrame:NSMakeRect(17,148,426,305)];
    // Reserve room beside the probe buttons even when macOS prefers overlay scrollbars.
    scroll.scrollerStyle=NSScrollerStyleLegacy;
    scroll.hasVerticalScroller=YES;
    [scroll tile];
    const CGFloat probeWidth=32;
    CGFloat pingRight=NSMinX(scroll.frame)+NSMaxX(scroll.contentView.frame)-probeWidth;
    [self label:@"ЗАДЕРЖКА" frame:NSMakeRect(pingRight-94,458,94,18)].alignment=NSTextAlignmentRight;
    self.list=[[NSTableView alloc] initWithFrame:scroll.contentView.bounds];
    self.list.headerView=nil;
    self.list.rowHeight=41;
    self.list.intercellSpacing=NSMakeSize(0,2);
    self.list.delegate=self;
    self.list.dataSource=self;
    if (@available(macOS 11.0,*)) self.list.style=NSTableViewStylePlain;
    if(tweed) {
        scroll.backgroundColor=color(0x26241E);
        self.list.backgroundColor=scroll.backgroundColor;
    }
    for(NSString *key in @[@"favorite",@"server",@"ping",@"probe"]) {
        NSTableColumn *col=[[NSTableColumn alloc] initWithIdentifier:key];
        BOOL server=[key isEqual:@"server"];
        col.resizingMask=server ? NSTableColumnAutoresizingMask : NSTableColumnNoResizing;
        col.width=server ? scroll.contentSize.width-32-76-probeWidth
            : [key isEqual:@"ping"] ? 76 : [key isEqual:@"probe"] ? probeWidth : 32;
        [self.list addTableColumn:col];
    }
    self.list.columnAutoresizingStyle=NSTableViewUniformColumnAutoresizingStyle;
    scroll.documentView=self.list;
    [win.contentView addSubview:scroll];
    self.status=[self label:@"" frame:NSMakeRect(18,115,424,21)];
    [self button:@"Проверить все" tag:6 frame:NSMakeRect(17,70,208,36)];
    [self button:@"Самый быстрый" tag:7 frame:NSMakeRect(235,70,208,36)];
    [self button:@"Выберите сервер" tag:5 frame:NSMakeRect(17,17,426,42)];
    [win center];
    return self;
}
@end

void ml_servers_show(bool tweed,void (*callback)(int,int,const char *)){
    sendAction=callback;
    if(!picker) picker=[[MLServers alloc] initWithTheme:tweed];
    [NSApp activateIgnoringOtherApps:YES];
    [picker.window makeKeyAndOrderFront:nil];
    [picker.window makeFirstResponder:picker.search];
}
void ml_servers_close(void){ [picker.window close]; }
void ml_servers_progress(const char *status){
    picker.status.stringValue=[NSString stringWithUTF8String:status];
}
void ml_servers_update(const char *json){
    NSDictionary *data=[NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:json length:strlen(json)] options:0 error:nil];
    picker.updating=YES;
    NSInteger old=picker.list.selectedRow;
    NSNumber *previous=old>=0 ? picker.rows[old][@"index"] : nil;
    if(![picker.rows isEqual:data[@"rows"]]){
        picker.rows=data[@"rows"];
        [picker.list reloadData];
    }
    if (data[@"selected"]==NSNull.null) [picker.list deselectAll:nil];
    else {
        NSInteger row=[data[@"selected"] integerValue];
        if(row!=picker.list.selectedRow)
            [picker.list selectRowIndexes:[NSIndexSet indexSetWithIndex:row] byExtendingSelection:NO];
        if(![previous isEqual:picker.rows[row][@"index"]]) [picker.list scrollRowToVisible:row];
    }
    picker.updating=NO;
    picker.header.on=[data[@"on"] boolValue];
    picker.header.needsDisplay=YES;
    picker.current.stringValue=data[@"current"];
    picker.current.toolTip=data[@"current"];
    picker.status.stringValue=data[@"status"];
    for(NSInteger tag=5;tag<=12;tag++) {
        if(tag>7 && tag<11) continue;
        NSButton *button=[picker.window.contentView viewWithTag:tag];
        if(tag>=11) {
            BOOL active=(tag==12)==[data[@"favorites_only"] boolValue];
            button.title=[NSString stringWithFormat:@"%@   %@",tag==11 ? @"Все серверы" : @"Избранное",data[tag==11 ? @"total" : @"stars"]];
            if(picker.tweed) [(MLPickerButton *)button setActive:active];
            else button.state=active;
        } else if(tag<=7) {
            button.enabled=[data[tag==5 ? @"enabled" : tag==6 ? @"test" : @"fastest"] boolValue];
            if(tag==5) button.title=data[@"choose"];
            if(tag==6) button.title=[data[@"testing"] boolValue] ? @"Проверяем…" : @"Проверить все";
        }
        button.needsDisplay=YES;
    }
}
