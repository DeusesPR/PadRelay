import gi
gi.require_version("Gtk", "3.0")
from gi.repository import Gtk, Pango


def style(widget, classes):
    for cls in classes.split():
        widget.get_style_context().add_class(cls)
    return widget


def box(vertical=False, gap=8, margin=0, css=""):
    b = Gtk.Box(orientation=Gtk.Orientation.VERTICAL if vertical else Gtk.Orientation.HORIZONTAL,
                spacing=gap)
    b.set_border_width(margin)
    return style(b, css)


def put(parent, child, grow=False):
    parent.pack_start(child, grow, grow, 0)
    return child


def label(text, css="", wrap=False):
    l = style(Gtk.Label(label=text, xalign=0), css)
    if wrap:
        l.set_line_wrap(True)
        l.set_line_wrap_mode(Pango.WrapMode.WORD_CHAR)
        l.set_max_width_chars(34)
    return l


def short(text, width=18, css=""):
    l = label(text, css)
    l.set_ellipsize(Pango.EllipsizeMode.END)
    l.set_max_width_chars(width)
    return l


def button(text, action, css="", tip=""):
    b = style(Gtk.Button.new_with_label(text), css)
    if tip:
        b.set_tooltip_text(tip)
    b.connect("clicked", lambda *_: action())
    return b


def combo(items, active, change=None, width=20):
    c = Gtk.ComboBoxText()
    for key, title in items.items():
        c.append(key, title)
    cell = c.get_cells()[0]
    cell.set_property("ellipsize", Pango.EllipsizeMode.END)
    cell.set_property("width-chars", width)
    if not c.set_active_id(active):
        c.set_active(0)
    if change:
        c.connect("changed", lambda w: change(w.get_active_id()))
    return c


def slider(parent, title, value, low, high, changed, unit="%"):
    line = put(parent, box())
    put(line, label(title, "dim-label"), True)
    readout = put(line, label(str(value) + unit))
    scale = Gtk.Scale.new_with_range(Gtk.Orientation.HORIZONTAL, low, high, 1)
    scale.set_draw_value(False)
    scale.set_value(int(value))

    def move(w):
        n = str(round(w.get_value()))
        readout.set_text(n + unit)
        changed(n)
    scale.connect("value-changed", move)
    return put(parent, scale)


def question(parent, title, text, accept="Continue", cancel="Cancel", *, close_accepts=False):
    d = Gtk.MessageDialog(transient_for=parent, modal=True, text=title)
    d.format_secondary_text(text)
    if cancel:
        d.add_button(cancel, Gtk.ResponseType.CANCEL)
    style(d.add_button(accept, Gtk.ResponseType.OK), "suggested-action")
    response = d.run()
    accepted = response == Gtk.ResponseType.OK or (close_accepts and response == Gtk.ResponseType.DELETE_EVENT)
    d.destroy()
    return accepted


def clear(parent):
    for widget in parent.get_children():
        widget.destroy()
