package settings

import (
	"os"
	"path/filepath"
	"testing"
)

func TestRoundTrip(t *testing.T) {
	path := filepath.Join(t.TempDir(), "sub", FileName)
	want := Settings{ControllerType: "dualsense", GyroPassthrough: true, Overlay: true}
	if err := want.Save(path); err != nil {
		t.Fatal(err)
	}
	got, exists, err := Load(path)
	if err != nil || !exists {
		t.Fatalf("load: exists=%v err=%v", exists, err)
	}
	if got != want {
		t.Fatalf("got %+v, want %+v", got, want)
	}
	if _, err := os.Stat(path + ".tmp"); !os.IsNotExist(err) {
		t.Fatal("temp file left behind")
	}
}

func TestMissingFileGivesDefaults(t *testing.T) {
	got, exists, err := Load(filepath.Join(t.TempDir(), FileName))
	if err != nil || exists {
		t.Fatalf("exists=%v err=%v", exists, err)
	}
	if got != Default() || got.ControllerType != "xbox360" || !got.Standalone {
		t.Fatalf("got %+v", got)
	}
}

func TestInvalidValuesFallBack(t *testing.T) {
	path := filepath.Join(t.TempDir(), FileName)
	if err := os.WriteFile(path, []byte(`{"controllerType":"bogus","gyroPassthrough":true}`), 0o644); err != nil {
		t.Fatal(err)
	}
	got, _, err := Load(path)
	if err != nil {
		t.Fatal(err)
	}
	if got.ControllerType != "xbox360" || !got.GyroPassthrough {
		t.Fatalf("got %+v", got)
	}
	if err := os.WriteFile(path, []byte(`{not json`), 0o644); err != nil {
		t.Fatal(err)
	}
	if got, _, err := Load(path); err == nil || got != Default() {
		t.Fatalf("corrupt file: got %+v err=%v", got, err)
	}
}

func TestAutoUpdateDefaultsOnWhenAbsent(t *testing.T) {
	path := filepath.Join(t.TempDir(), FileName)
	if err := os.WriteFile(path, []byte(`{"controllerType":"xbox360","standalone":true}`), 0o644); err != nil {
		t.Fatal(err)
	}
	got, _, err := Load(path)
	if err != nil || !got.AutoUpdate {
		t.Fatalf("%+v %v", got, err)
	}
	got.AutoUpdate = false
	got.LastUpdateCheck = 42
	if err := got.Save(path); err != nil {
		t.Fatal(err)
	}
	if again, _, _ := Load(path); again.AutoUpdate || again.LastUpdateCheck != 42 {
		t.Fatalf("%+v", again)
	}
}
