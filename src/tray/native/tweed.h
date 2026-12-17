#import <AppKit/AppKit.h>
static NSColor *color(unsigned hex) {
    return [NSColor colorWithSRGBRed:(hex >> 16) / 255.0 green:((hex >> 8) & 255) / 255.0
                              blue:(hex & 255) / 255.0 alpha:1];
}

static inline NSAttributedString *line(NSString *text, NSFont *font, unsigned ink, CGFloat spacing) {
    return [[NSAttributedString alloc] initWithString:text attributes:@{
        NSFontAttributeName:font, NSForegroundColorAttributeName:color(ink), NSKernAttributeName:@(spacing)
    }];
}

static inline void drawLamp(CGFloat cy,unsigned lamp) {
    for (NSNumber *d in @[@26,@22,@16]) {
        CGFloat r = d.doubleValue/2;
        [color(r==13 ? 0x918775 : r==11 ? 0x161710 : lamp) setFill];
        [[NSBezierPath bezierPathWithOvalInRect:NSMakeRect(30-r,cy-r,2*r,2*r)] fill];
    }
    [[NSColor colorWithWhite:1 alpha:.34] setFill];
    [[NSBezierPath bezierPathWithOvalInRect:NSMakeRect(25,cy-5,5,5)] fill];
}

static inline NSFont *brandFont(CGFloat size) {
    return [NSFont fontWithName:@"AvenirNext-Bold" size:size] ?: [NSFont boldSystemFontOfSize:size];
}

static NSFont *tweedText(CGFloat size) {
    return [NSFont fontWithName:@"AvenirNext-Medium" size:size] ?:
        [NSFont systemFontOfSize:size weight:NSFontWeightMedium];
}

static inline NSFont *tweedStatus(void) {
    return [NSFont fontWithName:@"Menlo-Regular" size:11] ?:
        [NSFont monospacedSystemFontOfSize:11 weight:NSFontWeightRegular];
}
