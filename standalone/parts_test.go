package standalone

import "testing"

func TestEditorPages(t *testing.T) {
	pages := map[string]int{}
	for _, p := range parts {
		if len(p.pages) == 0 {
			t.Fatalf("no pages for %s", p.id)
		}
		for _, id := range p.pages {
			pages[id]++
		}
	}
	for _, s := range sources {
		if pages[s.id] != 1 {
			t.Errorf("expected one page for %s, got %d", s.id, pages[s.id])
		}
		delete(pages, s.id)
	}
	for _, s := range axisSources {
		if pages[s.id] != 1 {
			t.Errorf("expected one analog page for %s, got %d", s.id, pages[s.id])
		}
		delete(pages, s.id)
	}
	if len(pages) > 0 {
		t.Errorf("unknown pages %v", pages)
	}
}

func TestActionGroups(t *testing.T) {
	if got := actionGroup(actions[actionIndex["a"]]); got != 0 {
		t.Fatalf("Xbox button group = %d, want 0", got)
	}
	if got := actionGroup(actions[actionIndex["key-32"]]); got != 1 {
		t.Fatalf("keyboard group = %d, want 1", got)
	}
	if got := actionGroup(actions[actionIndex["mouse-left"]]); got != 2 {
		t.Fatalf("mouse group = %d, want 2", got)
	}
	if got := actionGroup(actions[actionIndex["open-editor"]]); got != 3 {
		t.Fatalf("open-editor group = %d, want 3", got)
	}
	if got := actionGroup(actions[0]); got != 4 {
		t.Fatalf("unassigned group = %d, want 4", got)
	}
}
