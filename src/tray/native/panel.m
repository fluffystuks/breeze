#import <AppKit/AppKit.h>

// The action worker waits for the response while AppKit owns the dialog.
bool ml_dialog(bool critical, const char *message) {
    __block bool confirmed = false;
    dispatch_sync(dispatch_get_main_queue(), ^{
        NSAlert *alert = [[NSAlert alloc] init];
        alert.messageText = critical ? @"Не удалось запустить mihomo" : @"Доступна новая версия";
        alert.informativeText = [NSString stringWithUTF8String:message];
        [alert addButtonWithTitle:(critical ? @"Повторить" : @"Обновить")].keyEquivalent = @"";
        [alert addButtonWithTitle:(critical ? @"Закрыть" : @"Позже")].keyEquivalent = @"\r";
        [NSApp activateIgnoringOtherApps:YES];
        confirmed = [alert runModal] == NSAlertFirstButtonReturn;
    });
    return confirmed;
}
