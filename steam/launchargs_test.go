package steam

import (
	"slices"
	"testing"
)

func TestMergeCEFArgKeepsUserOptions(t *testing.T) {
	user := []string{"-silent", "-cef-disable-gpu", "-cef-disable-gpu-compositing"}
	got := mergeCEFArg(user, true)
	want := append(slices.Clone(user), "-cef-enable-debugging")
	if !slices.Equal(got, want) {
		t.Fatalf("got %v, want %v", got, want)
	}
	if len(user) != 3 {
		t.Fatalf("input slice modified: %v", user)
	}
}

func TestMergeCEFArgNotDuplicated(t *testing.T) {
	got := mergeCEFArg([]string{"-silent", "-cef-enable-debugging"}, true)
	if !slices.Equal(got, []string{"-silent", "-cef-enable-debugging"}) {
		t.Fatalf("got %v", got)
	}
	if got := mergeCEFArg([]string{"-silent"}, false); !slices.Equal(got, []string{"-silent"}) {
		t.Fatalf("got %v", got)
	}
}

func TestCleanClientArgs(t *testing.T) {
	got := cleanClientArgs([]string{"-silent", "steam://open/main", "-shutdown", "-cef-disable-gpu"})
	if !slices.Equal(got, []string{"-silent", "-cef-disable-gpu"}) {
		t.Fatalf("got %v", got)
	}
}
