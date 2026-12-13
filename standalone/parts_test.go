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
