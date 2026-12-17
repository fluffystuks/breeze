// Run in a separate AppKit process so modal editing never blocks the tray.
ObjC.import('AppKit')
function run() {
    const env = $.NSProcessInfo.processInfo.environment
    const edit = ObjC.unwrap(env.objectForKey('ML_EDIT')) === '1'
    const text = $.NSString.alloc.initWithDataEncoding(
        $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile, $.NSUTF8StringEncoding)
    const app = $.NSApplication.sharedApplication
    app.setActivationPolicy($.NSApplicationActivationPolicyAccessory)
    const alert = $.NSAlert.alloc.init
    alert.messageText = env.objectForKey('ML_TITLE')
    const scroll = $.NSScrollView.alloc.initWithFrame($.NSMakeRect(0,0,580,350))
    scroll.hasVerticalScroller = true
    scroll.borderType = $.NSBezelBorder
    const view = $.NSTextView.alloc.initWithFrame(scroll.contentView.bounds)
    view.richText = false
    view.automaticQuoteSubstitutionEnabled = false
    view.automaticDashSubstitutionEnabled = false
    view.automaticTextReplacementEnabled = false
    view.font = $.NSFont.userFixedPitchFontOfSize(13)
    view.string = text
    view.editable = edit
    view.selectable = true
    view.verticallyResizable = true
    view.autoresizingMask = $.NSViewWidthSizable
    view.textContainer.widthTracksTextView = true
    scroll.documentView = view
    alert.accessoryView = scroll
    alert.addButtonWithTitle(edit ? 'Применить' : 'Закрыть')
    if (edit) alert.addButtonWithTitle('Отмена')
    alert.window.initialFirstResponder = view
    app.activateIgnoringOtherApps(true)
    const response = alert.runModal
    if (edit && response === $.NSAlertFirstButtonReturn) return JSON.stringify(ObjC.unwrap(view.string))
}
