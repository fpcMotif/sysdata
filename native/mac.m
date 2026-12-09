// The Foundation and AppKit side: the disk's figures, property lists, the
// Trash and Finder, and the menu bar item with its window. TypeScript owns
// every decision; this file only draws what it is told and reports clicks.
//
// Clicks are queued and delivered from `ui_pump` after AppKit's own event
// handling returns, so TypeScript may rebuild a menu or reload the table
// from a click without re-entering AppKit mid-dispatch.
#import <AppKit/AppKit.h>
#include <malloc/malloc.h>
#include <stdbool.h>
#include <stdint.h>

typedef void (*sd_space_cb)(double free_bytes, double capacity, double purgeable);
typedef void (*sd_plist_cb)(const uint8_t *key, size_t key_len, int32_t kind, const uint8_t *text, size_t len,
                            double number);
typedef void (*ui_action_cb)(int32_t kind, int32_t tag, void *ctx);

static NSString *str(const uint8_t *p, size_t n) {
  NSString *s = [[NSString alloc] initWithBytes:p length:n encoding:NSUTF8StringEncoding];
  return s ?: @"";
}

void sd_disk_space(sd_space_cb cb) {
  @autoreleasepool {
    NSURL *url = [NSURL fileURLWithPath:@"/"];
    NSDictionary *v = [url resourceValuesForKeys:@[
      NSURLVolumeAvailableCapacityKey, NSURLVolumeTotalCapacityKey, NSURLVolumeAvailableCapacityForImportantUsageKey
    ] error:nil];
    double free_bytes = [v[NSURLVolumeAvailableCapacityKey] doubleValue];
    double capacity = [v[NSURLVolumeTotalCapacityKey] doubleValue];
    double important = [v[NSURLVolumeAvailableCapacityForImportantUsageKey] doubleValue];
    cb(free_bytes, capacity, important > free_bytes ? important - free_bytes : 0);
  }
}

// Top-level values of a property list, XML or binary, for the keys given
// (NUL-separated). Kinds: 1 string, 2 date (seconds since the epoch),
// 3 number, 4 bool.
void sd_plist(const uint8_t *p, size_t n, const uint8_t *keys, size_t keys_len, sd_plist_cb cb) {
  @autoreleasepool {
    NSDictionary *dict = [NSDictionary dictionaryWithContentsOfFile:str(p, n)];
    if (![dict isKindOfClass:[NSDictionary class]]) return;
    NSString *all = str(keys, keys_len);
    for (NSString *key in [all componentsSeparatedByString:@"\0"]) {
      if (key.length == 0) continue;
      id value = dict[key];
      const char *k = key.UTF8String;
      if ([value isKindOfClass:[NSString class]]) {
        const char *t = [value UTF8String];
        cb((const uint8_t *)k, strlen(k), 1, (const uint8_t *)t, strlen(t), 0);
      } else if ([value isKindOfClass:[NSDate class]]) {
        cb((const uint8_t *)k, strlen(k), 2, (const uint8_t *)"", 0, [value timeIntervalSince1970]);
      } else if ([value isKindOfClass:[NSNumber class]]) {
        bool b = CFGetTypeID((__bridge CFTypeRef)value) == CFBooleanGetTypeID();
        cb((const uint8_t *)k, strlen(k), b ? 4 : 3, (const uint8_t *)"", 0, [value doubleValue]);
      }
    }
  }
}

// Moves a path to this user's Trash; 0 when it went.
int32_t sd_trash(const uint8_t *p, size_t n) {
  @autoreleasepool {
    NSError *err = nil;
    BOOL ok = [[NSFileManager defaultManager] trashItemAtURL:[NSURL fileURLWithPath:str(p, n)]
                                            resultingItemURL:nil
                                                       error:&err];
    return ok ? 0 : (int32_t)(err.code ?: 1);
  }
}

void sd_reveal(const uint8_t *p, size_t n) {
  @autoreleasepool {
    NSURL *url = [NSURL fileURLWithPath:str(p, n)];
    [[NSWorkspace sharedWorkspace] activateFileViewerSelectingURLs:@[ url ]];
  }
}

bool sd_is_dark(void) {
  @autoreleasepool {
    NSString *style = [[NSUserDefaults standardUserDefaults] stringForKey:@"AppleInterfaceStyle"];
    return [style isEqualToString:@"Dark"];
  }
}

// ------------------------------------------------------------------- the UI

enum { ACT_MENU = 1, ACT_TOGGLE = 2, ACT_REVEAL = 3, ACT_BUTTON = 4, ACT_WINDOW_CLOSED = 5 };

@interface SDRow : NSObject
@property int32_t tag;
@property BOOL header, checked, checkable;
@property(copy) NSString *name, *size, *safety, *detail;
@end
@implementation SDRow
@end

@interface SDController : NSObject <NSTableViewDataSource, NSTableViewDelegate, NSWindowDelegate, NSMenuDelegate>
@property(strong) NSStatusItem *item;
@property(strong) NSMenu *building;
@property(strong) NSMutableArray<NSMenu *> *stack;
@property(strong) NSWindow *window;
@property(strong) NSTableView *table;
@property(strong) NSTextField *status;
@property(strong) NSMutableArray<SDRow *> *rows;
@property(strong) NSMutableArray<SDRow *> *pendingRows;
@property(strong) NSMutableArray<NSButton *> *buttons;
@property(strong) NSTextFieldCell *emptyCell;
@property(strong) NSButtonCell *switchCell;
@property(strong) NSTextFieldCell *textCell;
@property(strong) NSFont *sysFont;
@property(strong) NSFont *boldFont;
@property(strong) NSFont *monoFont;
@property(strong) NSFont *monoBoldFont;
@end

static SDController *C;
static ui_action_cb action_cb;
static void *action_ctx;
static int32_t queue[256][2];
static int queued;

static void post(int32_t kind, int32_t tag) {
  if (queued < 256) {
    queue[queued][0] = kind;
    queue[queued][1] = tag;
    queued++;
  }
}

static NSAttributedString *rowTitle(NSString *name, NSString *size, BOOL bold) {
  static NSDictionary *regName, *boldName, *regSize, *boldSize;
  static dispatch_once_t once;
  dispatch_once(&once, ^{
    NSMutableParagraphStyle *ps = [[NSMutableParagraphStyle alloc] init];
    ps.tabStops = @[ [[NSTextTab alloc] initWithTextAlignment:NSTextAlignmentRight location:420 options:@{}] ];
    NSFont *rf = [NSFont menuFontOfSize:0];
    NSFont *bf = [[NSFontManager sharedFontManager] convertFont:[NSFont menuBarFontOfSize:0] toHaveTrait:NSBoldFontMask];
    regName = @{NSFontAttributeName : rf, NSParagraphStyleAttributeName : ps};
    boldName = @{NSFontAttributeName : bf, NSParagraphStyleAttributeName : ps};
    regSize = @{
      NSFontAttributeName : [NSFont monospacedDigitSystemFontOfSize:rf.pointSize weight:NSFontWeightRegular],
      NSForegroundColorAttributeName : [NSColor secondaryLabelColor],
      NSParagraphStyleAttributeName : ps
    };
    boldSize = @{
      NSFontAttributeName : [NSFont monospacedDigitSystemFontOfSize:bf.pointSize weight:NSFontWeightBold],
      NSForegroundColorAttributeName : [NSColor secondaryLabelColor],
      NSParagraphStyleAttributeName : ps
    };
  });
  NSMutableAttributedString *s = [[NSMutableAttributedString alloc]
      initWithString:[NSString stringWithFormat:@"%@\t", name]
          attributes:bold ? boldName : regName];
  [s appendAttributedString:[[NSAttributedString alloc] initWithString:size attributes:bold ? boldSize : regSize]];
  return s;
}

@implementation SDController
- (void)menuClicked:(NSMenuItem *)sender { post(ACT_MENU, (int32_t)sender.tag); }
- (void)buttonClicked:(NSButton *)sender { post(ACT_BUTTON, (int32_t)sender.tag); }
- (void)doubleClicked:(id)sender {
  NSInteger r = self.table.clickedRow;
  if (r >= 0 && r < (NSInteger)self.rows.count && !self.rows[r].header) post(ACT_REVEAL, self.rows[r].tag);
}
- (NSInteger)numberOfRowsInTableView:(NSTableView *)tv { return (NSInteger)self.rows.count; }
- (id)tableView:(NSTableView *)tv objectValueForTableColumn:(NSTableColumn *)col row:(NSInteger)r {
  SDRow *row = self.rows[r];
  NSString *k = col.identifier;
  if ([k isEqualToString:@"check"]) return row.header ? @"" : @(row.checked ? NSControlStateValueOn : NSControlStateValueOff);
  if ([k isEqualToString:@"name"]) return row.name;
  if ([k isEqualToString:@"size"]) return row.size;
  return row.safety;
}
- (void)tableView:(NSTableView *)tv setObjectValue:(id)v forTableColumn:(NSTableColumn *)col row:(NSInteger)r {
  if (![col.identifier isEqualToString:@"check"]) return;
  SDRow *row = self.rows[r];
  if (row.header || !row.checkable) return;
  post(ACT_TOGGLE, row.tag);
}
- (NSCell *)tableView:(NSTableView *)tv dataCellForTableColumn:(NSTableColumn *)col row:(NSInteger)r {
  if (!col) return nil;
  SDRow *row = self.rows[r];
  if ([col.identifier isEqualToString:@"check"]) {
    if (row.header || !row.checkable) return self.emptyCell;
    return self.switchCell;
  }
  NSTextFieldCell *cell = self.textCell;
  if ([col.identifier isEqualToString:@"size"]) {
    cell.alignment = NSTextAlignmentRight;
    cell.font = row.header ? self.monoBoldFont : self.monoFont;
  } else {
    cell.alignment = NSTextAlignmentLeft;
    cell.font = row.header ? self.boldFont : self.sysFont;
  }
  if (!row.header && [col.identifier isEqualToString:@"safety"]) {
    cell.textColor = [row.safety isEqualToString:@"Safe"]     ? [NSColor systemGreenColor]
                     : [row.safety isEqualToString:@"Review"] ? [NSColor systemOrangeColor]
                                                              : [NSColor secondaryLabelColor];
  } else {
    cell.textColor = [NSColor labelColor];
  }
  return cell;
}
- (BOOL)tableView:(NSTableView *)tv shouldSelectRow:(NSInteger)r { return !self.rows[r].header; }
- (NSString *)tableView:(NSTableView *)tv toolTipForCell:(NSCell *)cell rect:(NSRectPointer)rect
            tableColumn:(NSTableColumn *)col row:(NSInteger)r mouseLocation:(NSPoint)p {
  return self.rows[r].detail;
}
- (BOOL)windowShouldClose:(NSWindow *)w {
  [w orderOut:nil];
  post(ACT_WINDOW_CLOSED, 0);
  return NO;
}
@end

void ui_init(void) {
  @autoreleasepool {
    [NSApplication sharedApplication];
    [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
    [NSApp finishLaunching];
    C = [[SDController alloc] init];
    C.stack = [NSMutableArray array];
    C.rows = [NSMutableArray array];
    C.pendingRows = [NSMutableArray array];
    C.buttons = [NSMutableArray array];
    C.emptyCell = [[NSTextFieldCell alloc] initTextCell:@""];
    C.switchCell = [[NSButtonCell alloc] init];
    [C.switchCell setButtonType:NSButtonTypeSwitch];
    C.switchCell.title = @"";
    C.textCell = [[NSTextFieldCell alloc] initTextCell:@""];
    C.textCell.lineBreakMode = NSLineBreakByTruncatingMiddle;
    C.sysFont = [NSFont systemFontOfSize:13];
    C.boldFont = [NSFont boldSystemFontOfSize:13];
    C.monoFont = [NSFont monospacedDigitSystemFontOfSize:13 weight:NSFontWeightRegular];
    C.monoBoldFont = [NSFont monospacedDigitSystemFontOfSize:13 weight:NSFontWeightBold];
    C.item = [[NSStatusBar systemStatusBar] statusItemWithLength:NSVariableStatusItemLength];
    C.item.button.title = @"…";
    C.item.button.toolTip = @"System Data";
  }
}

void ui_on_action(ui_action_cb cb, void *ctx) {
  action_cb = cb;
  action_ctx = ctx;
}

void ui_off_action(ui_action_cb cb, void *ctx) {
  (void)cb;
  (void)ctx;
  action_cb = NULL;
  action_ctx = NULL;
}

void ui_set_title(const uint8_t *p, size_t n) {
  @autoreleasepool {
    C.item.button.title = str(p, n);
  }
}

void ui_menu_begin(void) {
  @autoreleasepool {
    C.building = [[NSMenu alloc] init];
    C.building.autoenablesItems = NO;
    [C.stack removeAllObjects];
    [C.stack addObject:C.building];
  }
}

static NSMenu *top(void) { return C.stack.lastObject; }

void ui_menu_header(const uint8_t *np, size_t nn, const uint8_t *sp, size_t sn) {
  @autoreleasepool {
    NSMenuItem *mi = [[NSMenuItem alloc] init];
    mi.attributedTitle = rowTitle(str(np, nn), str(sp, sn), YES);
    mi.enabled = NO;
    [top() addItem:mi];
  }
}

// state: 0 off, 1 on (a tick). indent: menu indentation level.
void ui_menu_item(int32_t tag, const uint8_t *np, size_t nn, const uint8_t *sp, size_t sn, const uint8_t *tp,
                  size_t tn, bool enabled, int32_t state, int32_t indent) {
  @autoreleasepool {
    NSMenuItem *mi = [[NSMenuItem alloc] initWithTitle:str(np, nn) action:@selector(menuClicked:) keyEquivalent:@""];
    if (sn > 0) mi.attributedTitle = rowTitle(str(np, nn), str(sp, sn), NO);
    mi.target = C;
    mi.tag = tag;
    mi.enabled = enabled;
    mi.state = state ? NSControlStateValueOn : NSControlStateValueOff;
    mi.indentationLevel = indent;
    if (tn > 0) mi.toolTip = str(tp, tn);
    [top() addItem:mi];
  }
}

void ui_menu_sub_begin(const uint8_t *np, size_t nn, const uint8_t *sp, size_t sn, const uint8_t *tp, size_t tn,
                       int32_t indent) {
  @autoreleasepool {
    NSMenuItem *mi = [[NSMenuItem alloc] init];
    mi.title = str(np, nn);
    if (sn > 0) mi.attributedTitle = rowTitle(str(np, nn), str(sp, sn), NO);
    mi.indentationLevel = indent;
    if (tn > 0) mi.toolTip = str(tp, tn);
    NSMenu *sub = [[NSMenu alloc] init];
    sub.autoenablesItems = NO;
    mi.submenu = sub;
    [top() addItem:mi];
    [C.stack addObject:sub];
  }
}

void ui_menu_sub_end(void) {
  @autoreleasepool {
    if (C.stack.count > 1) [C.stack removeLastObject];
  }
}

void ui_menu_separator(void) {
  @autoreleasepool {
    [top() addItem:[NSMenuItem separatorItem]];
  }
}

void ui_menu_commit(void) {
  @autoreleasepool {
    C.item.menu = C.building;
    C.building = nil;
    [C.stack removeAllObjects];
  }
  malloc_zone_pressure_relief(NULL, 0);
}

// --------------------------------------------------------------- the window

void ui_rows_begin(void) {
  @autoreleasepool {
    [C.pendingRows removeAllObjects];
  }
}

void ui_row(int32_t tag, bool header, const uint8_t *np, size_t nn, const uint8_t *sp, size_t sn, const uint8_t *fp,
            size_t fn, const uint8_t *dp, size_t dn, bool checkable, bool checked) {
  @autoreleasepool {
    SDRow *r = [[SDRow alloc] init];
    r.tag = tag;
    r.header = header;
    r.name = str(np, nn);
    r.size = str(sp, sn);
    r.safety = str(fp, fn);
    r.detail = str(dp, dn);
    r.checkable = checkable;
    r.checked = checked;
    [C.pendingRows addObject:r];
  }
}

void ui_rows_commit(void) {
  @autoreleasepool {
    C.rows = [C.pendingRows mutableCopy];
    [C.pendingRows removeAllObjects];
    [C.table reloadData];
  }
  malloc_zone_pressure_relief(NULL, 0);
}

void ui_window_status(const uint8_t *p, size_t n) {
  @autoreleasepool {
    C.status.stringValue = str(p, n);
  }
}

// Buttons along the bottom, right to left, labels NUL-separated; each
// reports its index + 1.
static NSTableColumn *column(NSString *ident, NSString *title, CGFloat width) {
  NSTableColumn *c = [[NSTableColumn alloc] initWithIdentifier:ident];
  c.title = title;
  c.width = width;
  c.minWidth = width < 40 ? width : 40;
  return c;
}

void ui_window_show(const uint8_t *tp, size_t tn, const uint8_t *bp, size_t bn) {
  @autoreleasepool {
    if (!C.window) {
      NSRect frame = NSMakeRect(0, 0, 720, 560);
      NSWindow *w = [[NSWindow alloc]
          initWithContentRect:frame
                    styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskClosable | NSWindowStyleMaskResizable |
                              NSWindowStyleMaskMiniaturizable
                      backing:NSBackingStoreBuffered
                        defer:NO];
      w.releasedWhenClosed = NO;
      w.delegate = C;
      w.minSize = NSMakeSize(520, 320);
      NSView *content = w.contentView;

      NSScrollView *scroll = [[NSScrollView alloc] initWithFrame:NSMakeRect(0, 48, 720, 512)];
      scroll.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
      scroll.hasVerticalScroller = YES;
      NSTableView *t = [[NSTableView alloc] initWithFrame:scroll.bounds];
      [t addTableColumn:column(@"check", @"", 24)];
      [t addTableColumn:column(@"name", @"Name", 430)];
      [t addTableColumn:column(@"size", @"Size", 110)];
      [t addTableColumn:column(@"safety", @"Safety", 80)];
      t.columnAutoresizingStyle = NSTableViewFirstColumnOnlyAutoresizingStyle;
      t.usesAlternatingRowBackgroundColors = YES;
      t.dataSource = C;
      t.delegate = C;
      t.target = C;
      t.doubleAction = @selector(doubleClicked:);
      t.style = NSTableViewStyleFullWidth;
      scroll.documentView = t;
      [content addSubview:scroll];
      C.table = t;

      NSTextField *status = [NSTextField labelWithString:@""];
      status.frame = NSMakeRect(14, 15, 300, 18);
      status.autoresizingMask = NSViewWidthSizable | NSViewMaxYMargin;
      status.lineBreakMode = NSLineBreakByTruncatingTail;
      status.textColor = [NSColor secondaryLabelColor];
      [content addSubview:status];
      C.status = status;

      NSString *labels = str(bp, bn);
      CGFloat x = 720 - 12;
      NSInteger index = 0;
      for (NSString *label in [labels componentsSeparatedByString:@"\0"]) {
        index++;
        if (label.length == 0) continue;
        NSButton *b = [NSButton buttonWithTitle:label target:C action:@selector(buttonClicked:)];
        b.tag = index;
        [b sizeToFit];
        NSRect f = b.frame;
        f.size.width += 12;
        x -= f.size.width;
        f.origin = NSMakePoint(x, 10);
        b.frame = f;
        b.autoresizingMask = NSViewMinXMargin | NSViewMaxYMargin;
        if (index == 1) b.keyEquivalent = @"\r";
        [content addSubview:b];
        [C.buttons addObject:b];
        x -= 6;
      }
      [w center];
      C.window = w;
      [C.table reloadData];
    }
    C.window.title = str(tp, tn);
    [NSApp activateIgnoringOtherApps:YES];
    [C.window makeKeyAndOrderFront:nil];
  }
  malloc_zone_pressure_relief(NULL, 0);
}

bool ui_window_visible(void) { return C.window && C.window.visible; }

// 1 when the person chose the first button.
int32_t ui_confirm(const uint8_t *tp, size_t tn, const uint8_t *bp, size_t bn, const uint8_t *op, size_t on,
                   bool destructive) {
  @autoreleasepool {
    NSAlert *a = [[NSAlert alloc] init];
    a.messageText = str(tp, tn);
    a.informativeText = str(bp, bn);
    NSButton *ok = [a addButtonWithTitle:str(op, on)];
    if (destructive) ok.hasDestructiveAction = YES;
    [a addButtonWithTitle:@"Cancel"];
    [NSApp activateIgnoringOtherApps:YES];
    return [a runModal] == NSAlertFirstButtonReturn ? 1 : 0;
  }
}

void ui_alert(const uint8_t *tp, size_t tn, const uint8_t *bp, size_t bn) {
  @autoreleasepool {
    NSAlert *a = [[NSAlert alloc] init];
    a.messageText = str(tp, tn);
    a.informativeText = str(bp, bn);
    [NSApp activateIgnoringOtherApps:YES];
    [a runModal];
  }
}

// Handles events for up to `wait` seconds of idleness, then delivers the
// queued clicks. Returns how many events it handled.
int32_t ui_pump(double wait) {
  int32_t handled = 0;
  @autoreleasepool {
    NSDate *until = [NSDate dateWithTimeIntervalSinceNow:wait];
    for (;;) {
      NSEvent *e = [NSApp nextEventMatchingMask:NSEventMaskAny untilDate:until inMode:NSDefaultRunLoopMode dequeue:YES];
      if (!e) break;
      [NSApp sendEvent:e];
      handled++;
      until = [NSDate distantPast];
      if (queued) break;
    }
  }
  int n = queued;
  int32_t local[256][2];
  memcpy(local, queue, sizeof(int32_t) * 2 * (size_t)n);
  queued = 0;
  @autoreleasepool {
    for (int i = 0; i < n; i++)
      if (action_cb) action_cb(local[i][0], local[i][1], action_ctx);
  }
  if (handled > 0 || n > 0) malloc_zone_pressure_relief(NULL, 0);
  return handled;
}
