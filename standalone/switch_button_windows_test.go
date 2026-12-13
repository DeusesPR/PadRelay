package standalone

import (
	"reflect"
	"testing"
)

func hiddenButtonSwitch(t *testing.T, e *editor) *buttonSwitch {
	t.Helper()
	d := &buttonSwitch{source: e.button, sets: e.profiles.at(e.profile).Sets, existing: e.panel.shortcut}
	hiddenDialog(t, d, d.layout().template(), switchProc)
	return d
}

func (d *buttonSwitch) chooseOption(id, n int) {
	d.send(id, cbSetCurSel, uintptr(n), 0)
	buttonSwitchDialog(d.hwnd.Load(), wmCommand, uintptr(id|selectChanged<<16), 0)
}

func TestSwitchFromControl(t *testing.T) {
	e := offlineEditor(t, newProfile(""))
	clickView(t, e.backCanvas, "l4")
	d := hiddenButtonSwitch(t, e)
	if d.proposed.Hold != "l4" || d.proposed.HoldMS != 0 || d.proposed.Latch || d.target != 0 {
		t.Fatalf("unexpected shortcut defaults: %+v", d.proposed)
	}
	d.text(nameEdit, "Glide")
	if err := d.validateChoice(); err != nil {
		t.Fatal(err)
	}
	if e.hasChanges() {
		t.Fatal("opening or naming a shortcut changed the draft before acceptance")
	}
	e.applySwitch(d)
	if e.set != 1 || e.detail || e.activating || !e.dirty || armedShortcut.Load() != nil {
		t.Fatal("Edit buttons must open the new set with shortcut recording off")
	}
	clickView(t, e.canvas, "x")
	e.command(quickB, 0)
	e.command(doneButton, 0)
	p := e.profiles.Default
	if p.Sets[0].Hold != "l4" || p.Sets[0].Name != "Glide" || p.Sets[0].Bindings["x"].Output != "b" || p.binding(sourceIndex["x"]).Output != "x" {
		t.Fatal("remap must be isolated to the new set")
	}
	clickView(t, e.backCanvas, "l4")
	if !e.panel.reserved || e.panel.shortcut != 1 {
		t.Fatal("instant shortcut not visible on its button")
	}
	e.command(editSwitchedButtons, 0)
	if e.set != 1 || e.detail || e.activating {
		t.Fatal("editing a shortcut's controls should disarm the recorder")
	}
}

func TestMoveButtonShortcut(t *testing.T) {
	p := newProfile("")
	p.Sets = []actionSet{
		{Name: "Vehicle", Hold: "x", Second: "lb", Latch: true, HoldMS: 420, Notice: 2, Bindings: map[string]binding{"a": {Output: "b", Mode: modeHeld}}},
		{Name: "Glide", Hold: "l4"},
	}
	before := p.clone()
	e := offlineEditor(t, p)
	clickView(t, e.backCanvas, "r5")
	d := hiddenButtonSwitch(t, e)
	d.text(nameEdit, " vehicle ")
	if err := d.validateChoice(); err == nil {
		t.Fatal("accepted a duplicate name")
	}
	d.chooseOption(switchTargetList, 1)
	if d.proposed.HoldMS != 420 || !d.proposed.Latch || d.proposed.Second != "" || d.proposed.Hold != "r5" {
		t.Fatalf("incorrect move: %+v", d.proposed)
	}
	buttonSwitchDialog(d.hwnd.Load(), wmCommand, tabFirst, 0)
	d.chooseOption(switchStartList, 0)
	if !reflect.DeepEqual(e.profiles.Default, before) || e.hasChanges() {
		t.Fatal("changing choices modified the original set")
	}
	if err := d.validateChoice(); err != nil {
		t.Fatal(err)
	}
	e.applySwitch(d)
	expected := before.clone()
	expected.Sets[0].Hold, expected.Sets[0].Second = "r5", ""
	expected.Sets[0].HoldMS, expected.Sets[0].Latch = 0, false
	if !reflect.DeepEqual(e.profiles.Default, expected) || e.set != 1 {
		t.Fatalf("moving a shortcut lost mappings or feedback: %+v", e.profiles.Default.Sets)
	}
	clickView(t, e.backCanvas, "r5")
	edit := hiddenButtonSwitch(t, e)
	if edit.target != 1 {
		t.Fatal("should open the associated shortcut")
	}
	buttonSwitchDialog(edit.hwnd.Load(), wmCommand, tabThird, 0)
	edit.chooseOption(switchStartList, 1)
	if err := edit.validateChoice(); err != nil {
		t.Fatal(err)
	}
	e.applySwitch(edit)
	if got := e.profiles.Default.Sets[0]; !got.Latch || got.HoldMS != 250 || len(e.profiles.Default.Sets) != 2 {
		t.Fatalf("existing shortcut duplicated or lost: %+v", got)
	}
}

func TestQuickMappingPreview(t *testing.T) {
	dir := previewDirectory(t)
	p := newProfile("")
	p.Sets = []actionSet{{Name: "Driving", Hold: "rb", Second: "lb", Latch: true, HoldMS: 350, Bindings: map[string]binding{"a": {Output: "y", Mode: modeHeld}}}}
	e := offlineEditor(t, p)
	snap := func(name string) { e.syncDraft(); captureDialog(t, dir, name, e.style) }
	clickView(t, e.backCanvas, "l4")
	snap("quick-remap")
	d := hiddenButtonSwitch(t, e)
	d.text(nameEdit, "Flight")
	captureDialog(t, dir, "quick-new", d.style)
	d.chooseOption(switchTargetList, 1)
	captureDialog(t, dir, "quick-existing", d.style)
	d.chooseOption(switchTargetList, 0)
	if err := d.validateChoice(); err != nil {
		t.Fatal(err)
	}
	e.applySwitch(d)
	snap("quick-edit")
	clickView(t, e.canvas, "x")
	e.command(quickY, 0)
	e.command(rapidPress, 0)
	snap("quick-rapid")
	e.command(doneButton, 0)
	clickView(t, e.backCanvas, "l4")
	snap("quick-assigned")
	e.command(doneButton, 0)
	clickView(t, e.backCanvas, "rt")
	snap("quick-trigger")
	e.command(rapidPress, 0)
	snap("quick-trigger-repeat")
	e.command(buttonMore, 0)
	snap("quick-trigger-more")
	e.command(doneButton, 0)
	clickView(t, e.canvas, "y")
	e.command(groupKey, 0)
	snap("quick-keys")
	e.command(groupMouse, 0)
	snap("quick-mouse")
	e.command(doneButton, 0)
	snap("quick-overview")
}
