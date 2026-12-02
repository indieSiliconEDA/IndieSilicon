# IndieSilicon KLayout bridge macro.
#
# Run by IndieSilicon (never by hand):
#
#   klayout -nc -rx [-l <lyp>] -rm indie_bridge.py [<gds>]        (GUI)
#   klayout -zz -nc -rx -r indie_bridge.py                        (headless, protocol tests)
#
# It opens a TCP server on 127.0.0.1 (random port), writes {"port": N, "pid": P, ...} to the file
# named by INDIE_BRIDGE_PORT_FILE and then serves a JSON-lines protocol. The first line of every
# connection must be {"cmd": "hello", "token": "<INDIE_BRIDGE_TOKEN>"}; anything else closes it.
#
# Environment:
#   INDIE_BRIDGE_TOKEN      required, shared secret
#   INDIE_BRIDGE_PORT_FILE  required, where the port is announced (written atomically)
#   INDIE_BRIDGE_LOG        optional, a log file (errors from callbacks never pop a dialog)
#   INDIE_BRIDGE_HEADLESS   "1": no main window; a standalone LayoutView and a blocking loop
#
# Protocol (see crates/indie-layout/src/protocol.rs, which is the reference):
#   request   {"id": 7, "cmd": "zoom", ...args}
#   response  {"id": 7, "ok": true, ...result}  or  {"id": 7, "ok": false, "error": "..."}
#   event     {"event": "selection" | "closed", ...}     (no id)
#
# Written against the KLayout 0.30 Python API (developed on 0.30.7; the engine image pins 0.30.14).

import json
import os
import select
import socket
import sys
import time
import traceback

import pya

PROTOCOL_VERSION = 1
MAX_LINE = 1 << 20

_log_path = os.environ.get("INDIE_BRIDGE_LOG")


def log(msg):
    if not _log_path:
        return
    try:
        with open(_log_path, "a", encoding="utf-8") as f:
            f.write("%.3f %s\n" % (time.time(), msg))
    except Exception:
        pass


class BridgeError(Exception):
    pass


def _num(args, key):
    if key not in args:
        raise BridgeError("missing field '%s'" % key)
    v = args[key]
    if isinstance(v, bool) or not isinstance(v, (int, float)):
        raise BridgeError("field '%s' must be a number" % key)
    return float(v)


def _str(args, key):
    v = args.get(key)
    if not isinstance(v, str) or not v:
        raise BridgeError("missing or empty string field '%s'" % key)
    return v


def _color(value):
    """'#rrggbb' or an int -> int usable for Marker.color; None -> default red."""
    if value is None:
        return 0xFF0000
    if isinstance(value, int):
        return value & 0xFFFFFF
    if isinstance(value, str) and value.startswith("#") and len(value) == 7:
        return int(value[1:], 16)
    raise BridgeError("color must be '#rrggbb' or an integer")


class Bridge:
    def __init__(self, headless):
        self.headless = headless
        self.app = pya.Application.instance()
        self.mw = None if headless else self.app.main_window()
        self._view = None  # headless only
        self.markers = []
        self.rdbs = {}  # index -> ReportDatabase
        self.listeners = []  # (view, ...) kept alive
        self.token = os.environ["INDIE_BRIDGE_TOKEN"]
        self.server = None
        self.clients = []  # dicts: sock, buf, authed
        self.quit_requested = False
        self._hooked_view = None
        self.opening = False  # True while `open` swaps layouts (suppresses `closed`)

    # ---- view access -------------------------------------------------------

    def view(self):
        if self.headless:
            return self._view
        return self.mw.current_view()

    def need_view(self):
        v = self.view()
        if v is None:
            raise BridgeError("no layout is open")
        return v

    def hook_view(self):
        """Subscribe to selection changes of the current view (GUI only)."""
        v = self.view()
        if v is None or v is self._hooked_view:
            return
        self._hooked_view = v
        v.on_selection_changed += self._on_selection_changed

    # ---- helpers -----------------------------------------------------------

    def _dbu(self, view):
        return view.active_cellview().layout().dbu

    def _box_from(self, args, view):
        unit = args.get("unit", "um")
        x1, y1, x2, y2 = (_num(args, k) for k in ("x1", "y1", "x2", "y2"))
        if unit == "dbu":
            d = self._dbu(view)
            x1, y1, x2, y2 = x1 * d, y1 * d, x2 * d, y2 * d
        elif unit != "um":
            raise BridgeError("unit must be 'um' or 'dbu'")
        return pya.DBox(min(x1, x2), min(y1, y2), max(x1, x2), max(y1, y2))

    @staticmethod
    def _box_list(b):
        return [b.left, b.bottom, b.right, b.top]

    def _add_marker(self, view, box, color):
        m = pya.Marker(view)
        m.set(box)
        m.color = color
        m.frame_color = color
        m.line_width = 2
        m.vertex_size = 0
        self.markers.append(m)
        return len(self.markers) - 1

    def _viewport(self, view):
        return self._box_list(view.box())

    # ---- commands ----------------------------------------------------------

    def cmd_ping(self, args):
        return {
            "protocol": PROTOCOL_VERSION,
            "klayout": getattr(pya, "__version__", "unknown"),
            "headless": self.headless,
            "has_layout": self.view() is not None,
        }

    def cmd_open(self, args):
        path = _str(args, "path")
        if not os.path.isfile(path):
            raise BridgeError("no such file: %s" % path)
        lyp = args.get("lyp")
        if lyp is not None and not os.path.isfile(lyp):
            raise BridgeError("no such layer properties file: %s" % lyp)
        self.markers = []
        self.rdbs = {}
        if self.headless:
            self._view = pya.LayoutView()
            self._view.load_layout(path, True)
        else:
            self.opening = True
            try:
                self.mw.close_all()
                self.mw.load_layout(path, 1)
            finally:
                self.opening = False
        view = self.need_view()
        if lyp:
            view.load_layer_props(lyp)
        view.max_hier()
        view.zoom_fit()
        self._hooked_view = None
        self.hook_view()
        return self._layout_info(view)

    def _layout_info(self, view):
        cv = view.active_cellview()
        layout = cv.layout()
        bbox = cv.cell.dbbox()
        return {
            "path": cv.filename(),
            "top_cell": cv.cell.name,
            "dbu": layout.dbu,
            "bbox": self._box_list(bbox),
            "layers": layout.layer_indexes().__len__(),
            "viewport": self._viewport(view),
        }

    def cmd_info(self, args):
        return self._layout_info(self.need_view())

    def cmd_zoom(self, args):
        view = self.need_view()
        box = self._box_from(args, view)
        if box.width() <= 0 or box.height() <= 0:
            raise BridgeError("zoom box must have a positive width and height")
        view.zoom_box(box)
        return {"viewport": self._viewport(view)}

    def cmd_zoom_fit(self, args):
        view = self.need_view()
        view.zoom_fit()
        return {"viewport": self._viewport(view)}

    def cmd_load_rdb(self, args):
        path = _str(args, "path")
        if not os.path.isfile(path):
            raise BridgeError("no such file: %s" % path)
        view = self.need_view()
        rdb = pya.ReportDatabase("indie")
        rdb.load(path)
        index = view.add_rdb(rdb)
        self.rdbs[index] = rdb
        if not self.headless:
            try:
                view.show_rdb(index, view.active_cellview_index())
            except Exception as e:  # the marker browser is a convenience only
                log("show_rdb failed: %s" % e)
        cats = []
        for c in rdb.each_category():
            self._collect_categories(c, cats)
        return {"index": index, "name": rdb.name(), "items": rdb.num_items(), "categories": cats}

    def _collect_categories(self, cat, out):
        out.append(
            {
                "id": cat.rdb_id(),
                "path": cat.path(),
                "description": cat.description,
                "count": cat.num_items(),
            }
        )
        for sub in cat.each_sub_category():
            self._collect_categories(sub, out)

    def _find_rdb(self, args):
        if "rdb" in args:
            rdb = self.rdbs.get(args["rdb"])
            if rdb is None:
                raise BridgeError("no report database with index %s" % args["rdb"])
            return rdb
        if not self.rdbs:
            raise BridgeError("no report database is loaded (use load_rdb first)")
        return self.rdbs[max(self.rdbs)]

    def _category_items(self, rdb, cat):
        items = list(rdb.each_item_per_category(cat.rdb_id()))
        for sub in cat.each_sub_category():
            items.extend(self._category_items(rdb, sub))
        return items

    @staticmethod
    def _value_bbox(value):
        for name in ("box", "polygon", "edge", "edge_pair", "path", "text"):
            if getattr(value, "is_" + name)():
                obj = getattr(value, name)()
                return obj.bbox() if hasattr(obj, "bbox") else None
        return None

    def cmd_select_marker(self, args):
        view = self.need_view()
        rdb = self._find_rdb(args)
        category = args.get("category")
        if isinstance(category, int) and not isinstance(category, bool):
            cat = rdb.category_by_id(category)
        elif isinstance(category, str) and category:
            cat = rdb.category_by_path(category)
        else:
            raise BridgeError("category must be a path string or an id")
        if cat is None:
            raise BridgeError("unknown category %r" % (category,))
        index = args.get("index", 0)
        if isinstance(index, bool) or not isinstance(index, int):
            raise BridgeError("index must be an integer")
        items = self._category_items(rdb, cat)
        if not 0 <= index < len(items):
            raise BridgeError("marker index %d out of range (category has %d items)" % (index, len(items)))
        item = items[index]
        box = None
        for v in item.each_value():
            b = self._value_bbox(v)
            if b is not None:
                box = b if box is None else box + b
        if box is None:
            raise BridgeError("the marker has no geometry")
        margin = max(box.width(), box.height(), 0.1) * 0.5
        self.markers = []
        self._add_marker(view, box, _color(args.get("color")))
        view.zoom_box(box.enlarged(margin, margin))
        return {
            "category": cat.path(),
            "index": index,
            "count": len(items),
            "box": self._box_list(box),
            "viewport": self._viewport(view),
        }

    def cmd_highlight_box(self, args):
        view = self.need_view()
        if args.get("clear"):
            self.markers = []
        box = self._box_from(args, view)
        hid = self._add_marker(view, box, _color(args.get("color")))
        return {"highlight": hid, "count": len(self.markers)}

    def cmd_clear_highlights(self, args):
        self.markers = []
        return {"count": 0}

    def cmd_screenshot(self, args):
        view = self.need_view()
        path = _str(args, "path")
        w = int(_num(args, "w"))
        h = int(_num(args, "h"))
        if not (16 <= w <= 16384 and 16 <= h <= 16384):
            raise BridgeError("image size must be between 16 and 16384 pixels")
        view.save_image(path, w, h)
        if not os.path.isfile(path):
            raise BridgeError("KLayout did not write %s" % path)
        return {"path": path, "w": w, "h": h, "bytes": os.path.getsize(path)}

    def cmd_quit(self, args):
        self.quit_requested = True
        return {}

    # ---- events ------------------------------------------------------------

    def _on_selection_changed(self):
        try:
            view = self.view()
            if view is None:
                return
            sel = list(view.each_object_selected())
            if not sel:
                self.broadcast({"event": "selection", "count": 0})
                return
            first = sel[0]
            cv = view.cellview(first.cv_index())
            layout = cv.layout()
            info = layout.get_info(first.layer)
            ev = {"event": "selection", "count": len(sel), "cell": layout.cell_name(first.cell_index)}
            ev["layer"] = "%d/%d" % (info.layer, info.datatype)
            ev["layer_number"] = info.layer
            ev["datatype"] = info.datatype
            if info.name:
                ev["layer_name"] = info.name
            if first.is_cell_inst():
                b = first.inst().dbbox()
            else:
                b = first.shape.dbbox()
            b = first.dtrans() * b if hasattr(first, "dtrans") else b
            ev["box"] = self._box_list(b)
            self.broadcast(ev)
        except Exception:
            log("selection event failed: " + traceback.format_exc())

    def broadcast(self, ev):
        for c in list(self.clients):
            if c["authed"]:
                self._send(c, ev)

    # ---- server ------------------------------------------------------------

    def start_server(self):
        s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        s.bind(("127.0.0.1", 0))
        s.listen(4)
        s.setblocking(False)
        self.server = s
        port = s.getsockname()[1]
        path = os.environ["INDIE_BRIDGE_PORT_FILE"]
        tmp = path + ".tmp"
        with open(tmp, "w", encoding="utf-8") as f:
            json.dump(
                {
                    "port": port,
                    "pid": os.getpid(),
                    "protocol": PROTOCOL_VERSION,
                    "klayout": getattr(pya, "__version__", "unknown"),
                },
                f,
            )
        os.replace(tmp, path)
        log("listening on 127.0.0.1:%d" % port)

    def _send(self, c, obj):
        try:
            c["sock"].sendall((json.dumps(obj, separators=(",", ":")) + "\n").encode("utf-8"))
        except Exception:
            self._drop(c)

    def _drop(self, c):
        if c in self.clients:
            self.clients.remove(c)
        try:
            c["sock"].close()
        except Exception:
            pass

    def poll(self):
        """One non-blocking pass: accept, read, dispatch. Never raises."""
        try:
            self._poll()
        except Exception:
            log("poll failed: " + traceback.format_exc())

    def _poll(self):
        socks = [self.server] + [c["sock"] for c in self.clients]
        ready, _, _ = select.select(socks, [], [], 0)
        for s in ready:
            if s is self.server:
                try:
                    conn, _ = self.server.accept()
                except BlockingIOError:
                    continue
                conn.settimeout(2.0)
                self.clients.append({"sock": conn, "buf": b"", "authed": False})
                continue
            c = next((c for c in self.clients if c["sock"] is s), None)
            if c is None:
                continue
            try:
                data = s.recv(65536)
            except Exception:
                data = b""
            if not data:
                self._drop(c)
                continue
            c["buf"] += data
            if len(c["buf"]) > MAX_LINE and b"\n" not in c["buf"]:
                self._drop(c)
                continue
            while b"\n" in c["buf"] and c in self.clients:
                line, c["buf"] = c["buf"].split(b"\n", 1)
                if line.strip():
                    self._handle_line(c, line)

    def _handle_line(self, c, line):
        rid = None
        try:
            req = json.loads(line.decode("utf-8"))
            if not isinstance(req, dict):
                raise BridgeError("request must be a JSON object")
            rid = req.get("id")
            cmd = req.get("cmd")
            if not c["authed"]:
                import hmac

                if cmd != "hello" or not hmac.compare_digest(str(req.get("token", "")), self.token):
                    log("rejected unauthenticated client")
                    self._drop(c)
                    return
                c["authed"] = True
                self._send(c, {"id": rid, "ok": True, "protocol": PROTOCOL_VERSION})
                return
            handler = getattr(self, "cmd_" + str(cmd), None) if isinstance(cmd, str) and cmd.isidentifier() else None
            if handler is None or cmd == "hello":
                raise BridgeError("unknown command '%s'" % (cmd,))
            result = handler(req) or {}
            resp = {"id": rid, "ok": True}
            resp.update(result)
            self._send(c, resp)
        except BridgeError as e:
            self._send(c, {"id": rid, "ok": False, "error": str(e)})
        except Exception as e:
            log("command failed: " + traceback.format_exc())
            self._send(c, {"id": rid, "ok": False, "error": "%s: %s" % (type(e).__name__, e)})

    def shutdown(self):
        self.broadcast({"event": "closed"})
        for c in list(self.clients):
            self._drop(c)
        if self.server is not None:
            try:
                self.server.close()
            except Exception:
                pass


_bridge = None
_timer = None


_tick_count = 0


def _dismiss_tip_dialogs():
    """KLayout opens a modal 'Tip' dialog (about the hierarchy depth of the selection mode)
    the first time a layout is shown with a fresh configuration. A modal dialog blocks the
    macro started with -rr, so the bridge is started with -rm and closes such tips itself."""
    for w in pya.QApplication.instance().topLevelWidgets():
        if w.windowTitle == "Tip" and w.isVisible():
            w.reject()


def _gui_tick():
    global _tick_count
    b = _bridge
    _tick_count += 1
    if _tick_count % 20 == 0:
        try:
            _dismiss_tip_dialogs()
        except Exception:
            log("dismissing tip failed: " + traceback.format_exc())
    b.poll()
    if b.view() is not None:
        b.hook_view()
    if b.quit_requested:
        b.shutdown()
        pya.Application.instance().exit(0)


def main():
    global _bridge, _timer
    headless = os.environ.get("INDIE_BRIDGE_HEADLESS") == "1"
    _bridge = Bridge(headless)
    _bridge.start_server()
    if headless:
        while not _bridge.quit_requested:
            _bridge.poll()
            time.sleep(0.002)
        _bridge.shutdown()
        return
    _bridge.hook_view()

    def on_view_closed(_index):
        try:
            if not _bridge.opening and _bridge.mw.current_view() is None:
                _bridge.broadcast({"event": "closed"})
        except Exception:
            log("on_view_closed failed: " + traceback.format_exc())

    _bridge.mw.on_view_closed += on_view_closed
    _timer = pya.QTimer()
    _timer.interval = 5
    _timer.timeout = _gui_tick
    _timer.start()


log("bridge macro started")
try:
    main()
except Exception:
    log("bridge failed to start: " + traceback.format_exc())
    raise
