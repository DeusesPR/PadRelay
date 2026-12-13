package meta

import (
	"strings"
	"testing"
)

func TestDescriptionIncludesLegalNotices(t *testing.T) {
	got := Description()
	for _, want := range []string{
		Version,
		"© 2026 PadRelay contributors",
		"SISR and VIIPER © 2025–2026 Peter Repukat",
		"GPL-3.0-or-later",
		"without warranty",
		SourceURL,
	} {
		if !strings.Contains(got, want) {
			t.Errorf("Description() missing %q:\n%s", want, got)
		}
	}
}

func TestDescriptionBuildDetails(t *testing.T) {
	if text := describe("v1.0.0", "unknown", "unknown"); !strings.HasPrefix(text, "PadRelay v1.0.0\n") || strings.Contains(text, "unknown") {
		t.Fatal("source ZIP builds should omit unavailable build metadata")
	}
	if text := describe("v1.0.0", "ad017ac", "2026-12-12"); !strings.HasPrefix(text, "PadRelay v1.0.0 (ad017ac) · 2026-12-12\n") {
		t.Fatal("checkout builds should identify their revision")
	}
}
