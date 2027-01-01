import AppKit

final class Screen: NSView, NSWindowDelegate {
    var socket: URLSessionWebSocketTask?
    var bitmap: NSBitmapImageRep?
    var readyForDrop = false
    let shared: UnsafeMutableRawPointer? = {
        guard let path = ProcessInfo.processInfo.environment["TINYDROID_FRAME"] else { return nil }
        let fd = Darwin.open(path, O_RDONLY | O_NOFOLLOW)
        guard fd >= 0 else { return nil }
        defer { close(fd) }
        var info = stat()
        guard fstat(fd,&info) == 0, info.st_uid == geteuid(), info.st_mode & 0o077 == 0,
              info.st_mode & S_IFMT == S_IFREG, info.st_size == 16 << 20 else { return nil }
        let ptr = mmap(nil,16 << 20,PROT_READ,MAP_SHARED,fd,0)
        return ptr == MAP_FAILED ? nil : ptr
    }()
    deinit { if let shared { munmap(shared,16 << 20) } }
    var sharedFrames = 0
    override var acceptsFirstResponder: Bool { true }
    override var isFlipped: Bool { true }
    var area: NSRect {
        guard let b = bitmap else { return .zero }
        let scale = min(bounds.width/b.size.width, bounds.height/b.size.height)
        let w = b.size.width*scale, h = b.size.height*scale
        return NSRect(x:(bounds.width-w)/2,y:(bounds.height-h)/2,width:w,height:h)
    }
    override func draw(_ rect: NSRect) {
        NSColor.black.setFill()
        rect.fill()
        bitmap?.draw(in: area, from: .zero, operation: .copy, fraction: 1, respectFlipped: true, hints: nil)
    }
    func send(_ text: String) {
        socket?.send(.string(text)) { error in
            if let error { NSLog("Send failed: %@",error.localizedDescription) }
            else if text.hasPrefix("t 0 ") || text.hasPrefix("t 1 ") { NSLog("Touch %d",text.hasPrefix("t 0 ") ? 0 : 1) }
        }
    }
    func connect() {
        let port = Int(ProcessInfo.processInfo.environment["TINYDROID_WINDOW_PORT"] ?? "8080") ?? 8080
        var r = URLRequest(url: URL(string:"ws://127.0.0.1:\(port)/ws")!)
        r.setValue("http://127.0.0.1:\(port)", forHTTPHeaderField:"Origin")
        if shared != nil { r.setValue("1",forHTTPHeaderField:"X-TinyDroid-Frame") }
        let s = URLSession.shared.webSocketTask(with:r)
        s.maximumMessageSize = 32 << 20
        socket = s
        s.resume()
        receive(s)
    }
    func receive(_ s: URLSessionWebSocketTask) {
        s.receive { result in DispatchQueue.main.async {
            guard s === self.socket else { return }
            switch result {
            case .failure(let e):
                NSLog("%@",e.localizedDescription)
                self.window?.title = "Tinydroid · Connecting…"
                self.socket = nil
                // The host may still be binding its listener when we first connect.
                DispatchQueue.main.asyncAfter(deadline:.now()+0.5) {
                    guard self.window != nil else { return }
                    self.connect()
                }
                return
            case .success(.data(let d)):
                if self.frameData(d) { self.needsDisplay = true; self.send("ok") }
                else { NSLog("Invalid frame"); s.cancel(); return }
            default: break
            }
            self.receive(s)
        }}
    }
    func frameData(_ d: Data) -> Bool {
        guard d.count >= 12, d.count%4 == 0 else { return false }
        return d.withUnsafeBytes { raw in
            let h = raw.bindMemory(to:UInt16.self)
            let w = Int(h[0]), height = Int(h[1]), x = Int(h[2]), y = Int(h[3]), width = Int(h[4]), rows = Int(h[5])
            guard w > 0, height > 0, w*height <= 16777216, x+width <= w, y+rows <= height else { return false }
            if bitmap?.pixelsWide != w || bitmap?.pixelsHigh != height {
                bitmap = NSBitmapImageRep(bitmapDataPlanes:nil,pixelsWide:w,pixelsHigh:height,bitsPerSample:8,samplesPerPixel:4,hasAlpha:true,isPlanar:false,colorSpaceName:.deviceRGB,bytesPerRow:w*4,bitsPerPixel:32)
                guard let pixels = bitmap?.bitmapData else { return false }
                memset(pixels,0,w*height*4)
                window?.title = "Tinydroid · Intel   \(w) × \(height)"
                NSLog("Frame %dx%d",w,height)
            }
            guard let pixels = bitmap?.bitmapData else { return false }
            if d.count == 12 {
                guard let shared, w*height <= 4194304, width > 0, rows > 0 else { return false }
                // Keep a private image for redraws after the server receives "ok".
                for row in y..<(y+rows) {
                    let offset = (row*w+x)*4
                    memcpy(pixels+offset, shared+offset, width*4)
                }
                sharedFrames += 1
                if sharedFrames == 1 { NSLog("AppKit: shared frame received") }
                return true
            }
            let src = raw.bindMemory(to:UInt32.self)
            var i = 3
            for row in y..<(y+rows) {
                var col = x
                while col < x+width {
                    guard i < src.count else { return false }
                    let k = src[i]; i += 1
                    let literal = k & 0x80000000 != 0
                    let count = literal ? Int(k & 65535) : Int(k)
                    let words = literal ? count : 1
                    guard count > 0, col+count <= x+width, i+words <= src.count else { return false }
                    let dest = pixels.advanced(by:4*(row*w+col))
                    if literal { memcpy(dest,src.baseAddress!+i,4*count) }
                    else { memset_pattern4(dest,src.baseAddress!+i,4*count) }
                    col += count; i += words
                }
            }
            return i == src.count
        }
    }
    func point(_ event: NSEvent) -> String? {
        guard let b = bitmap, area.width > 0 else { return nil }
        let p = convert(event.locationInWindow,from:nil)
        let x = max(0,min(b.pixelsWide-1,Int((p.x-area.minX)*b.size.width/area.width)))
        let y = max(0,min(b.pixelsHigh-1,Int((p.y-area.minY)*b.size.height/area.height)))
        return "\(x) \(y)"
    }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    override func rightMouseDown(with event: NSEvent) { tap(4) }
    var pressed = false
    var release: String?
    func finishTouch() {
        if let p = release { send("t 1 "+p); release = nil }
    }
    var gesture = 0
    var downAt = 0.0
    var lastInput = ""
    override func mouseDown(with e: NSEvent) {
        if area.contains(convert(e.locationInWindow,from:nil)), let p = point(e) { finishTouch(); gesture += 1; pressed = true; downAt = ProcessInfo.processInfo.systemUptime; send("t 0 "+p) }
    }
    override func mouseDragged(with e: NSEvent) { if pressed, let p = point(e) { send("t 2 "+p) } }
    override func mouseUp(with e: NSEvent) {
        guard pressed, let p = point(e) else { return }
        pressed = false
        release = p
        // Keep a quick click down until the game can sample it on another frame.
        let id = gesture
        let delay = max(0,0.24 - (ProcessInfo.processInfo.systemUptime - downAt))
        if delay > 0.10 {
            DispatchQueue.main.asyncAfter(deadline:.now()+0.10) {
                if self.gesture == id, self.release != nil { self.send("t 2 "+p) }
            }
        }
        DispatchQueue.main.asyncAfter(deadline:.now()+delay) { if self.gesture == id { self.finishTouch() } }
    }
    override func scrollWheel(with e: NSEvent) {
        let scale: CGFloat = e.hasPreciseScrollingDeltas ? 1.4 : 46
        if let p = point(e) { send("w \(p) \(scale*e.scrollingDeltaX) \(scale*e.scrollingDeltaY) 0") }
    }
    @objc func key(_ sender: AnyObject) { let tag = (sender as? NSControl)?.tag ?? (sender as? NSMenuItem)?.tag ?? 4; tap(tag) }
    func tap(_ k: Int) { send("k 0 \(k) 0"); send("k 1 \(k) 0") }
    @objc func turnScreen() { send("turn") }
    @objc func reconnect() { socket?.cancel(); bitmap = nil; connect() }
    @objc func openApk() {
        let p = NSOpenPanel()
        p.allowsMultipleSelection = false
        p.canChooseDirectories = false
        if p.runModal() == .OK, let u = p.url { sendFile(path: u.path) }
    }
    @objc func toggleFullscreen() { NSApp.keyWindow?.toggleFullScreen(nil) }
    @objc func toggleNet() { send("net") }
    override func keyDown(with e: NSEvent) {
        if let k = [53:4,36:66,51:67,48:61,123:21,124:22,125:20,126:19][Int(e.keyCode)] { tap(k) }
        else if !e.modifierFlags.contains(.command), let text = e.characters { lastInput = text; send("x "+text) }
    }
    @objc func copyInput() {
        let pb = NSPasteboard.general
        pb.clearContents()
        if !lastInput.isEmpty { pb.setString(lastInput, forType: NSPasteboard.PasteboardType.string) }
    }
    @objc func paste() {
        if let t = NSPasteboard.general.string(forType: NSPasteboard.PasteboardType.string), !t.isEmpty { send("x "+t) }
    }
    func sendFile(path: String) {
        let url = URL(fileURLWithPath: path)
        let name = url.lastPathComponent
        let size = (try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0
        send("file \(size) \(name)")
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self = self else { return }
            do {
                let h = try FileHandle(forReadingFrom: url)
                defer { try? h.close() }
                while true {
                    let chunk = try h.read(upToCount: 60000) ?? Data()
                    if chunk.isEmpty { break }
                    let sem = DispatchSemaphore(value: 0)
                    self.socket?.send(.data(chunk)) { _ in sem.signal() }
                    _ = sem.wait(timeout: .now() + 30)
                }
            } catch {
                NSLog("sendFile: %@", error.localizedDescription)
            }
            self.send("done")
        }
    }
    override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation { .copy }
    override func draggingUpdated(_ sender: NSDraggingInfo) -> NSDragOperation { .copy }
    override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
        let pb = sender.draggingPasteboard
        guard let items = pb.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL] else { return false }
        var ok = false
        for u in items { if u.isFileURL { sendFile(path: u.path); ok = true } }
        return ok
    }
    func windowWillClose(_ notification: Notification) { socket?.cancel(); NSApp.terminate(nil) }
}
final class NavBar: NSView {
    weak var target: Screen?
    let items: [(String, Selector, Int)] = [
        ("Back", #selector(Screen.key(_:)), 4),
        ("Home", #selector(Screen.key(_:)), 3),
        ("Rotate", #selector(Screen.turnScreen), 0),
        ("Open APK", #selector(Screen.openApk), 0),
        ("Network", #selector(Screen.toggleNet), 0),
        ("Fullscreen", #selector(Screen.toggleFullscreen), 0),
    ]
    override func draw(_ dirtyRect: NSRect) {
        NSColor(calibratedRed: 0.10, green: 0.12, blue: 0.18, alpha: 1).setFill()
        bounds.fill()
        let w = bounds.width / CGFloat(items.count)
        for (i, it) in items.enumerated() {
            let r = NSRect(x: CGFloat(i) * w + 4, y: 6, width: w - 8, height: bounds.height - 12)
            NSColor(calibratedRed: 0.22, green: 0.26, blue: 0.36, alpha: 1).setFill()
            NSBezierPath(roundedRect: r, xRadius: 6, yRadius: 6).fill()
            let attrs: [NSAttributedString.Key: Any] = [.foregroundColor: NSColor.white, .font: NSFont.systemFont(ofSize: 12, weight: .medium)]
            let s = NSAttributedString(string: it.0, attributes: attrs)
            let sz = s.size()
            s.draw(at: NSPoint(x: r.midX - sz.width/2, y: r.midY - sz.height/2))
        }
    }
    override func mouseDown(with event: NSEvent) {
        let p = convert(event.locationInWindow, from: nil)
        let w = bounds.width / CGFloat(items.count)
        let i = min(max(Int(p.x / w), 0), items.count - 1)
        let it = items[i]
        guard let t = target else { return }
        if it.2 != 0 || it.1 == #selector(Screen.key(_:)) {
            let dummy = NSMenuItem()
            dummy.tag = it.2
            _ = t.perform(it.1, with: dummy)
        } else {
            _ = t.perform(it.1)
        }
    }
}
let app = NSApplication.shared
let screen = Screen()
screen.registerForDraggedTypes([.fileURL])
app.setActivationPolicy(.regular)
let window = NSWindow(contentRect:NSRect(x:0,y:0,width:420,height:760),styleMask:[.titled,.closable,.miniaturizable,.resizable],backing:.buffered,defer:false)
window.minSize = NSSize(width:320,height:560)
let container = NSView(frame: window.contentView!.bounds)
container.autoresizingMask = [.width, .height]
let barH: CGFloat = 44
let bar = NavBar(frame: NSRect(x: 0, y: container.bounds.height - barH, width: container.bounds.width, height: barH))
bar.autoresizingMask = [.width, .minYMargin]
bar.target = screen
screen.frame = NSRect(x: 0, y: 0, width: container.bounds.width, height: container.bounds.height - barH)
screen.autoresizingMask = [.width, .height]
container.addSubview(screen)
container.addSubview(bar)
window.contentView = container
window.title = "Tinydroid"
window.delegate = screen
window.makeKeyAndOrderFront(nil)
let menu = NSMenu()
let menuItem = NSMenuItem()
menuItem.submenu = NSMenu(title:"TinyDroid")
for (title,shortcut,action,code) in [("Back","[",#selector(Screen.key(_:)),4),("Home","1",#selector(Screen.key(_:)),3),("Recent","9",#selector(Screen.key(_:)),187),("Rotate","t",#selector(Screen.turnScreen),0),("Copy","⌘C",#selector(Screen.copyInput),0),("Paste","⌘V",#selector(Screen.paste),0),("Connect again","l",#selector(Screen.reconnect),0),("Quit","q",#selector(NSApplication.terminate(_:)),0)] {
    let sub = NSMenuItem(title:title, action:action, keyEquivalent:shortcut)
    sub.target = screen
    sub.tag = code
    menuItem.submenu?.addItem(sub)
}
menu.addItem(menuItem)
app.mainMenu = menu
screen.connect()
app.activate(ignoringOtherApps:true)
app.run()
