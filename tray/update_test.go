package tray

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"fyne.io/systray"
	"padrelay.local/padrelay/cmd"
	"padrelay.local/padrelay/settings"
	"padrelay.local/padrelay/update"
)

type harness struct {
	tr         *tray
	srv        *httptest.Server
	hits       atomic.Int32
	status        int
	releaseTag    string
	extraReleases []map[string]any
	dlStatus      int
	dlBody        []byte
	boxes         []string
	answer        bool
	balloons      []string
	titles        []string
	available     []string
	nextAvailable []string
	openedURLs    []string
	started       []string
	quits      int
	asked      []bool
	allow      bool
	path       string
	now        time.Time
}

func newHarness(t *testing.T, current string, withDigest bool) *harness {
	h := &harness{
		status:     200,
		releaseTag: "padrelay-v0.4.0",
		answer:     true,
		allow:      true,
		now:        time.Date(2026, 12, 12, 12, 0, 0, 0, time.UTC),
	}
	body := []byte("installer")
	sum := sha256.Sum256(body)
	digest := ""
	if withDigest {
		digest = "sha256:" + hex.EncodeToString(sum[:])
	}
	h.srv = httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if strings.HasPrefix(r.URL.Path, "/dl/") {
			if h.dlStatus != 0 && h.dlStatus != 200 {
				http.Error(w, "x", h.dlStatus)
				return
			}
			if h.dlBody != nil {
				w.Write(h.dlBody)
				return
			}
			w.Write(body)
			return
		}
		h.hits.Add(1)
		if h.status != 200 {
			http.Error(w, "x", h.status)
			return
		}
		var list []map[string]any
		if h.releaseTag != "" {
			list = append(list, map[string]any{
				"tag_name": h.releaseTag, "prerelease": false,
				"assets": []map[string]any{{"name": update.AssetName, "browser_download_url": h.srv.URL + "/dl/x", "digest": digest, "size": len(body)}},
			})
		}
		list = append(list, h.extraReleases...)
		if list == nil {
			list = []map[string]any{}
		}
		json.NewEncoder(w).Encode(list)
	}))
	t.Cleanup(h.srv.Close)
	h.path = filepath.Join(t.TempDir(), "padrelay.json")
	h.tr = &tray{Options: Options{
		Settings: settings.Default(), SettingsPath: h.path,
		Context:         &cmd.Context{QuitFn: func() { h.quits++ }},
		UpdateAvailable: func(v string) { h.available = append(h.available, v) },
		NextAvailable:   func(v string) { h.nextAvailable = append(h.nextAvailable, v) },
		ReleaseEditor:   func(sw bool) bool { h.asked = append(h.asked, sw); return h.allow },
	}}
	h.tr.client = &update.Client{Current: current, Repo: "o/r", API: h.srv.URL, AllowHTTP: true}
	h.tr.tempDir = t.TempDir()
	h.tr.now = func() time.Time { return h.now }
	h.tr.msgBox = func(text string, yesNo bool) bool { h.boxes = append(h.boxes, text); return h.answer }
	h.tr.balloon = func(title, text string) { h.balloons = append(h.balloons, text) }
	h.tr.setTitle = func(s string) { h.titles = append(h.titles, s) }
	h.tr.startProc = func(path, args string) error { h.started = append(h.started, path+"|"+args); return nil }
	h.tr.openURL = func(url string) error { h.openedURLs = append(h.openedURLs, url); return nil }
	return h
}

func (h *harness) autoCheck(ctx context.Context) {
	if h.tr.autoCheckDue() {
		h.tr.checkUpdates(ctx, automaticCheck)
	}
}

func TestAutoCheckFindsUpdateAndChangesMenu(t *testing.T) {
	h := newHarness(t, "v0.3.0", true)
	var available []string
	h.tr.UpdateAvailable = func(v string) { available = append(available, v) }
	h.autoCheck(t.Context())
	if len(h.balloons) != 1 || h.balloons[0] != "PadRelay v0.4.0 is available" {
		t.Fatalf("balloons %v", h.balloons)
	}
	if len(h.titles) != 1 || h.titles[0] != "Update PadRelay to v0.4.0…" || len(h.boxes) != 0 {
		t.Fatalf("titles %v boxes %v", h.titles, h.boxes)
	}
	saved, _, _ := settings.Load(h.path)
	if saved.LastUpdateCheck != h.now.Unix() {
		t.Fatalf("last check not persisted: %+v", saved)
	}
	// Same version again does not re-announce.
	h.now = h.now.Add(25 * time.Hour)
	h.autoCheck(t.Context())
	if len(h.balloons) != 1 {
		t.Fatal("balloon repeated")
	}
	if len(available) != 1 || available[0] != "0.4.0" {
		t.Fatalf("editor updates: %v", available)
	}
}

func TestDailyCheckSchedule(t *testing.T) {
	h := newHarness(t, "v0.3.0", true)
	first := h.now.Add(autoCheckDelay)
	check := func(want time.Duration) {
		t.Helper()
		if got := h.tr.autoCheckDelayUntil(first); got != want {
			t.Fatalf("next check in %s, want %s", got, want)
		}
	}
	check(30 * time.Second)
	h.now = first
	check(0)
	h.autoCheck(t.Context())
	check(24 * time.Hour)
	h.now = h.now.Add(23 * time.Hour)
	first = h.now.Add(autoCheckDelay) // restart doesn't reset the daily limit
	check(time.Hour)
	h.tr.Settings.AutoUpdate = false
	if h.tr.autoCheckTimer(first) != nil {
		t.Fatal("scheduled while disabled")
	}
	h.now = h.now.Add(2 * time.Hour)
	h.tr.Settings.AutoUpdate = true
	check(0)
	h.autoCheck(t.Context())
	check(24 * time.Hour)
	if h.hits.Load() != 2 {
		t.Fatal("missing daily check")
	}
}

func TestAutoCheckThrottleAndSwitch(t *testing.T) {
	h := newHarness(t, "v0.3.0", true)
	h.autoCheck(t.Context())
	h.now = h.now.Add(23 * time.Hour)
	h.autoCheck(t.Context())
	if h.hits.Load() != 1 {
		t.Fatalf("throttle failed: %d", h.hits.Load())
	}
	h.now = h.now.Add(2 * time.Hour)
	h.autoCheck(t.Context())
	if h.hits.Load() != 2 {
		t.Fatalf("not rechecked after 24h: %d", h.hits.Load())
	}
	h.now = h.now.Add(48 * time.Hour)
	h.tr.Settings.AutoUpdate = false
	h.autoCheck(t.Context())
	if h.hits.Load() != 2 {
		t.Fatal("checked while disabled")
	}
}

func TestAutoCheckSilentOnFailureAndUpToDate(t *testing.T) {
	h := newHarness(t, "v0.3.0", true)
	h.status = 404
	h.autoCheck(t.Context())
	h.tr2(t, "v0.4.0")
	h.autoCheck(t.Context())
	if len(h.boxes)+len(h.balloons)+len(h.titles) != 0 {
		t.Fatalf("not silent: %v %v %v", h.boxes, h.balloons, h.titles)
	}
	// Failed attempt still counts toward the throttle.
	if h.tr.Settings.LastUpdateCheck == 0 {
		t.Fatal("attempt not recorded")
	}
}

func (h *harness) tr2(t *testing.T, cur string) {
	h.status = 200
	h.now = h.now.Add(25 * time.Hour)
	h.tr.client.Current = cur
}

func TestDevBuildNeverChecks(t *testing.T) {
	h := newHarness(t, "dev", true)
	h.autoCheck(t.Context())
	h.tr.checkUpdates(t.Context(), manualCheck)
	if h.hits.Load() != 0 || len(h.balloons) != 0 {
		t.Fatalf("dev build hit the network: %d", h.hits.Load())
	}
	if len(h.boxes) != 1 || !strings.Contains(h.boxes[0], "development build of PadRelay") {
		t.Fatalf("unexpected development build message %v", h.boxes)
	}
}

func TestEditorAndTrayCheckPadRelay(t *testing.T) {
	for _, source := range []string{"editor", "tray"} {
		t.Run(source, func(t *testing.T) {
			h := newHarness(t, "v0.4.0", true)
			requests, menu := make(chan struct{}, 1), make(chan struct{}, 1)
			h.tr.Tray = &Tray{}
			h.tr.UpdateRequests = requests
			h.tr.checkItem = &systray.MenuItem{ClickedCh: menu}
			if source == "editor" {
				requests <- struct{}{}
			} else {
				menu <- struct{}{}
			}
			close(requests)
			ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
			defer cancel()
			reply := make(chan string, 1)
			h.tr.msgBox = func(text string, _ bool) bool {
				reply <- text
				cancel()
				return false
			}
			h.tr.run(ctx)
			select {
			case got := <-reply:
				if got != "PadRelay v0.4.0 is up to date." || h.hits.Load() != 1 {
					t.Fatalf("got %q, requests %d", got, h.hits.Load())
				}
			default:
				t.Fatal("no answer to the manual request")
			}
		})
	}
}

func TestManualCheckMessages(t *testing.T) {
	h := newHarness(t, "v0.4.0", true)
	h.tr.checkUpdates(t.Context(), manualCheck)
	if len(h.boxes) != 1 || h.boxes[0] != "PadRelay v0.4.0 is up to date." {
		t.Fatalf("%v", h.boxes)
	}
	h = newHarness(t, "v0.3.0", true)
	h.status = 404
	h.tr.checkUpdates(t.Context(), manualCheck)
	if len(h.boxes) != 1 || h.boxes[0] != failureText || len(h.started) != 0 {
		t.Fatalf("%v", h.boxes)
	}
}

func TestManualUpdateAnswerNo(t *testing.T) {
	h := newHarness(t, "v0.3.0", true)
	h.answer = false
	h.tr.checkUpdates(t.Context(), manualCheck)
	if len(h.boxes) != 1 || h.boxes[0] != "PadRelay v0.4.0 is available. Update now?" {
		t.Fatalf("%v", h.boxes)
	}
	if len(h.started) != 0 || h.quits != 0 || len(h.asked) != 0 {
		t.Fatal("declined update proceeded")
	}
	if len(h.titles) != 1 { // menu still offers the update
		t.Fatalf("titles %v", h.titles)
	}
}

func TestUpdateHappyPath(t *testing.T) {
	h := newHarness(t, "v0.3.0", true)
	h.tr.checkUpdates(t.Context(), manualCheck)
	if len(h.started) != 1 || !strings.HasSuffix(strings.Split(h.started[0], "|")[0], update.AssetName) ||
		!strings.HasSuffix(h.started[0], "|/SILENT /SUPPRESSMSGBOXES /NORESTART /UPDATE") {
		t.Fatalf("started %v", h.started)
	}
	if h.quits != 1 || len(h.asked) != 1 || h.asked[0] {
		t.Fatalf("quits=%d asked=%v", h.quits, h.asked)
	}
}

func TestUpdateCancelAtEditorPrompt(t *testing.T) {
	h := newHarness(t, "v0.3.0", true)
	h.allow = false
	h.tr.checkUpdates(t.Context(), manualCheck)
	if len(h.started) != 0 || h.quits != 0 || len(h.asked) != 1 {
		t.Fatalf("started=%v quits=%d asked=%v", h.started, h.quits, h.asked)
	}
	if files, err := os.ReadDir(h.tr.tempDir); err != nil || len(files) != 0 {
		t.Fatalf("download still present after cancellation: %v %v", files, err)
	}
}

func TestFailedDownloadRefreshesRelease(t *testing.T) {
	h := newHarness(t, "v0.3.0", true)
	h.autoCheck(t.Context())
	if h.tr.pending == nil {
		t.Fatal("missing cached update")
	}
	// Simulate a replaced asset whose digest no longer matches the release.
	h.dlBody = []byte("corrupted")
	h.tr.checkUpdates(t.Context(), manualCheck)
	if h.tr.pending != nil || h.titles[len(h.titles)-1] != checkTitle ||
		len(h.available) != 2 || h.available[1] != "" ||
		len(h.started) != 0 || h.quits != 0 || h.hits.Load() != 2 {
		t.Fatalf("failed verification left update cached or badge set: pending=%v titles=%v available=%v hits=%d",
			h.tr.pending, h.titles, h.available, h.hits.Load())
	}
	h.dlBody = nil
	h.tr.checkUpdates(t.Context(), manualCheck)
	if h.hits.Load() != 3 || len(h.started) != 1 || h.quits != 1 || len(h.available) != 3 || h.available[2] != "0.4.0" {
		t.Fatalf("recheck requests=%d starts=%v quits=%d available=%v", h.hits.Load(), h.started, h.quits, h.available)
	}
}

func TestDownload404ClearsCachedReleaseAndBadge(t *testing.T) {
	h := newHarness(t, "v0.3.0", true)
	h.autoCheck(t.Context())
	h.dlStatus = http.StatusNotFound
	h.tr.checkUpdates(t.Context(), manualCheck)
	if h.tr.pending != nil || h.titles[len(h.titles)-1] != checkTitle ||
		len(h.available) != 2 || h.available[1] != "" ||
		len(h.started) != 0 || h.quits != 0 {
		t.Fatalf("download 404 did not clear state: pending=%v titles=%v available=%v", h.tr.pending, h.titles, h.available)
	}
	if got := h.boxes[len(h.boxes)-1]; got != "Couldn’t download the PadRelay update. Try again later." {
		t.Fatalf("unexpected dialog: %q", got)
	}
}

func TestWithdrawnReleaseClearedBeforeManualInstall(t *testing.T) {
	h := newHarness(t, "v0.3.0", true)
	h.autoCheck(t.Context())
	if h.tr.pending == nil || len(h.available) != 1 || h.available[0] != "0.4.0" {
		t.Fatalf("initial auto check failed: pending=%v available=%v", h.tr.pending, h.available)
	}
	// Withdraw the release on the server; manual click must revalidate before offering it.
	h.releaseTag = ""
	h.tr.checkUpdates(t.Context(), manualCheck)
	if h.hits.Load() != 2 {
		t.Fatalf("manual check did not revalidate: hits=%d", h.hits.Load())
	}
	if h.tr.pending != nil {
		t.Fatalf("withdrawn release still cached: %+v", h.tr.pending)
	}
	if h.titles[len(h.titles)-1] != checkTitle {
		t.Fatalf("tray menu title not reset: %v", h.titles)
	}
	if len(h.available) != 2 || h.available[1] != "" {
		t.Fatalf("editor badge not cleared: %v", h.available)
	}
	if len(h.boxes) != 1 || h.boxes[0] != "PadRelay v0.3.0 is up to date." {
		t.Fatalf("unexpected dialog: %v", h.boxes)
	}
	if len(h.started) != 0 || h.quits != 0 || len(h.asked) != 0 {
		t.Fatalf("withdrawn release proceeded: started=%v quits=%d asked=%v", h.started, h.quits, h.asked)
	}
}

func TestWithdrawnReleaseClearedByAutoCheck(t *testing.T) {
	h := newHarness(t, "v0.3.0", true)
	h.autoCheck(t.Context())
	h.releaseTag = ""
	h.now = h.now.Add(25 * time.Hour)
	h.autoCheck(t.Context())
	if h.tr.pending != nil || h.titles[len(h.titles)-1] != checkTitle ||
		len(h.available) != 2 || h.available[1] != "" ||
		len(h.balloons) != 1 || len(h.boxes) != 0 {
		t.Fatalf("auto withdrawal did not clear silently: pending=%v titles=%v available=%v balloons=%v boxes=%v",
			h.tr.pending, h.titles, h.available, h.balloons, h.boxes)
	}
	// Subsequent empty automatic checks should not emit redundant clears.
	h.now = h.now.Add(25 * time.Hour)
	h.autoCheck(t.Context())
	if len(h.titles) != 2 || len(h.available) != 2 {
		t.Fatalf("redundant clear notifications: titles=%v available=%v", h.titles, h.available)
	}
	// Republishing announces again.
	h.releaseTag = "padrelay-v0.4.0"
	h.now = h.now.Add(25 * time.Hour)
	h.autoCheck(t.Context())
	if h.tr.pending == nil || len(h.available) != 3 || h.available[2] != "0.4.0" || len(h.balloons) != 2 {
		t.Fatalf("republished release not announced: pending=%v available=%v balloons=%v", h.tr.pending, h.available, h.balloons)
	}
}

func TestTemporaryErrorPreservesCachedRelease(t *testing.T) {
	h := newHarness(t, "v0.3.0", true)
	h.autoCheck(t.Context())
	if h.tr.pending == nil || len(h.available) != 1 || h.available[0] != "0.4.0" {
		t.Fatalf("missing initial cached release")
	}
	h.status = http.StatusServiceUnavailable
	h.now = h.now.Add(25 * time.Hour)
	h.autoCheck(t.Context())
	if h.tr.pending == nil || len(h.titles) != 1 || len(h.available) != 1 || len(h.boxes) != 0 {
		t.Fatalf("auto temporary error cleared cached release: pending=%v titles=%v available=%v boxes=%v",
			h.tr.pending, h.titles, h.available, h.boxes)
	}
	// Manual check during a temporary error also preserves cached state without installing.
	h.tr.checkUpdates(t.Context(), manualCheck)
	if h.tr.pending == nil || len(h.titles) != 1 || len(h.available) != 1 ||
		len(h.boxes) != 1 || h.boxes[0] != failureText || len(h.started) != 0 || h.quits != 0 {
		t.Fatalf("manual temporary error altered state: pending=%v titles=%v available=%v boxes=%v started=%v",
			h.tr.pending, h.titles, h.available, h.boxes, h.started)
	}
	// Once the server recovers, manual check revalidates and installs.
	h.status = http.StatusOK
	h.tr.checkUpdates(t.Context(), manualCheck)
	if len(h.started) != 1 || h.quits != 1 {
		t.Fatalf("recovery install failed: started=%v quits=%d", h.started, h.quits)
	}
}

func TestInstallerFailureAllowsRetry(t *testing.T) {
	h := newHarness(t, "v0.3.0", true)
	start := h.tr.startProc
	h.tr.startProc = func(string, string) error { return errors.New("could not start setup") }
	h.tr.checkUpdates(t.Context(), manualCheck)
	if files, err := os.ReadDir(h.tr.tempDir); err != nil || len(files) != 0 || h.quits != 0 {
		t.Fatalf("failed start left %v, quits=%d err=%v", files, h.quits, err)
	}
	h.tr.startProc = start
	h.tr.checkUpdates(t.Context(), manualCheck)
	if len(h.started) != 1 || h.quits != 1 || h.hits.Load() != 2 {
		t.Fatalf("starts=%v quits=%d requests=%d", h.started, h.quits, h.hits.Load())
	}
}

func TestUpdateRefusedWithoutDigest(t *testing.T) {
	h := newHarness(t, "v0.3.0", false)
	h.tr.checkUpdates(t.Context(), manualCheck)
	if len(h.started) != 0 || h.quits != 0 || len(h.asked) != 0 {
		t.Fatal("installed without digest")
	}
	if got := h.boxes[len(h.boxes)-1]; got != failureText {
		t.Fatalf("%q", got)
	}
}

func TestAutoUpdateSettingPersists(t *testing.T) {
	h := newHarness(t, "v0.3.0", true)
	if !h.tr.Settings.AutoUpdate {
		t.Fatal("default should be on")
	}
	h.tr.handleAutoUpdate()
	s, _, _ := settings.Load(h.path)
	if s.AutoUpdate {
		t.Fatal("not persisted off")
	}
	h.tr.handleAutoUpdate()
	if s, _, _ = settings.Load(h.path); !s.AutoUpdate {
		t.Fatal("not persisted on")
	}
}

type roundTripFunc func(*http.Request) (*http.Response, error)

func (f roundTripFunc) RoundTrip(req *http.Request) (*http.Response, error) { return f(req) }

// Pause the first request before it reaches the local server. A click while
// it is running must surface one interactive result even for errors.
func TestManualAndStartupChecksShareResult(t *testing.T) {
	for _, tc := range []struct {
		name, current string
		first         checkMode
		status        int
		want          string
	}{
		{"already current", "v0.4.0", automaticCheck, 200, "PadRelay v0.4.0 is up to date."},
		{"new version", "v0.3.0", automaticCheck, 200, "PadRelay v0.4.0 is available. Update now?"},
		{"network error", "v0.3.0", automaticCheck, 503, failureText},
		{"manual first", "v0.4.0", manualCheck, 200, "PadRelay v0.4.0 is up to date."},
	} {
		t.Run(tc.name, func(t *testing.T) {
			h := newHarness(t, tc.current, true)
			h.status, h.answer = tc.status, false
			started, resume, done := make(chan struct{}), make(chan struct{}), make(chan struct{})
			var count atomic.Int32
			h.tr.client.HTTP = &http.Client{Transport: roundTripFunc(func(r *http.Request) (*http.Response, error) {
				if count.Add(1) == 1 {
					close(started)
					select {
					case <-resume:
					case <-r.Context().Done():
						return nil, r.Context().Err()
					}
				}
				return http.DefaultTransport.RoundTrip(r)
			})}
			ctx := t.Context()
			go func() {
				defer close(done)
				h.tr.checkUpdates(ctx, tc.first)
			}()
			select {
			case <-started:
			case <-done:
				t.Fatal("no request")
			}
			h.tr.checkUpdates(ctx, manualCheck)
			h.tr.checkUpdates(ctx, automaticCheck)
			h.tr.checkUpdates(ctx, manualCheck)
			close(resume)
			<-done
			if count.Load() != 1 || h.hits.Load() != 1 || len(h.boxes) != 1 || h.boxes[0] != tc.want || len(h.balloons)+len(h.started) != 0 {
				t.Fatalf("requests=%d hits=%d boxes=%v balloons=%v starts=%v", count.Load(), h.hits.Load(), h.boxes, h.balloons, h.started)
			}
			if h.tr.active != noCheck {
				t.Fatal("a later manual check would be blocked")
			}
		})
	}
}

func TestOneInstallerAcrossRepeatedRequests(t *testing.T) {
	h := newHarness(t, "v0.3.0", true)
	downloads := 0
	h.tr.downloadFn = func(ctx context.Context, info *update.Info) (string, error) {
		downloads++
		if downloads == 1 {
			h.tr.checkUpdates(ctx, manualCheck)
			h.tr.checkUpdates(ctx, automaticCheck)
		}
		return filepath.Join(h.tr.tempDir, update.AssetName), nil
	}
	h.autoCheck(t.Context())
	h.tr.checkUpdates(t.Context(), manualCheck)
	// Simulate one more click queued as the installer starts and the app exits.
	h.tr.checkUpdates(t.Context(), manualCheck)
	if downloads != 1 || len(h.started) != 1 || h.quits != 1 || h.hits.Load() != 2 || len(h.boxes) != 1 {
		t.Fatalf("downloads=%d starts=%v quits=%d hits=%d boxes=%v", downloads, h.started, h.quits, h.hits.Load(), h.boxes)
	}
}

func TestManualJoinWithdrawnInFlightAutoCheck(t *testing.T) {
	h := newHarness(t, "v0.3.0", true)
	h.autoCheck(t.Context())
	h.releaseTag = ""
	started, resume, done := make(chan struct{}), make(chan struct{}), make(chan struct{})
	var count atomic.Int32
	h.tr.client.HTTP = &http.Client{Transport: roundTripFunc(func(r *http.Request) (*http.Response, error) {
		if count.Add(1) == 1 {
			close(started)
			select {
			case <-resume:
			case <-r.Context().Done():
				return nil, r.Context().Err()
			}
		}
		return http.DefaultTransport.RoundTrip(r)
	})}
	ctx := t.Context()
	go func() {
		defer close(done)
		h.tr.checkUpdates(ctx, automaticCheck)
	}()
	select {
	case <-started:
	case <-done:
		t.Fatal("no request")
	}
	h.tr.checkUpdates(ctx, manualCheck)
	close(resume)
	<-done
	if h.tr.pending != nil || h.tr.active != noCheck ||
		len(h.available) != 2 || h.available[1] != "" ||
		h.titles[len(h.titles)-1] != checkTitle ||
		len(h.boxes) != 1 || h.boxes[0] != "PadRelay v0.3.0 is up to date." {
		t.Fatalf("pending=%v active=%v available=%v titles=%v boxes=%v",
			h.tr.pending, h.tr.active, h.available, h.titles, h.boxes)
	}
}

func nextReleaseEntry(srvURL, tag string) map[string]any {
	body := []byte("next")
	sum := sha256.Sum256(body)
	return map[string]any{
		"tag_name": tag, "draft": false, "prerelease": false,
		"assets": []map[string]any{{
			"name": update.NextAssetName, "state": "uploaded",
			"browser_download_url": srvURL + "/dl/" + update.NextAssetName,
			"digest":               "sha256:" + hex.EncodeToString(sum[:]),
			"size":                 len(body),
		}},
	}
}

func TestAutoCheckAnnouncesNextOnceAndClears(t *testing.T) {
	h := newHarness(t, "v1.2.2", true)
	h.releaseTag = ""
	h.extraReleases = []map[string]any{nextReleaseEntry(h.srv.URL, "padrelay-next-v2.0.1")}
	h.autoCheck(t.Context())
	if len(h.balloons) != 1 || !strings.Contains(h.balloons[0], "PadRelay 2.0.1 (rewritten in Rust)") {
		t.Fatalf("balloons = %v", h.balloons)
	}
	if len(h.titles) != 1 || h.titles[0] != "Get PadRelay 2.0.1 (new Rust edition)…" {
		t.Fatalf("titles = %v", h.titles)
	}
	if len(h.nextAvailable) != 1 || h.nextAvailable[0] != "2.0.1" || len(h.boxes) != 0 {
		t.Fatalf("nextAvailable=%v boxes=%v", h.nextAvailable, h.boxes)
	}
	// Repeat after 25h does not re-announce the same PadRelay 2 version.
	h.now = h.now.Add(25 * time.Hour)
	h.autoCheck(t.Context())
	if len(h.balloons) != 1 {
		t.Fatalf("next balloon repeated: %v", h.balloons)
	}
	// Withdrawing clears the notice and menu title.
	h.extraReleases = nil
	h.now = h.now.Add(25 * time.Hour)
	h.autoCheck(t.Context())
	if len(h.nextAvailable) != 2 || h.nextAvailable[1] != "" || h.titles[len(h.titles)-1] != checkTitle {
		t.Fatalf("clear failed: nextAvailable=%v titles=%v", h.nextAvailable, h.titles)
	}
}

func TestManualCheckOpensNextRelease(t *testing.T) {
	h := newHarness(t, "v1.2.2", true)
	h.releaseTag = ""
	h.extraReleases = []map[string]any{nextReleaseEntry(h.srv.URL, "padrelay-next-v2.0.1")}
	h.answer = false
	h.tr.checkUpdates(t.Context(), manualCheck)
	if len(h.boxes) != 1 || !strings.Contains(h.boxes[0], "full rewrite in Rust") ||
		!strings.Contains(h.boxes[0], "Bring over Legacy profiles") || !strings.Contains(h.boxes[0], "Steam Input") {
		t.Fatalf("boxes = %v", h.boxes)
	}
	if len(h.openedURLs) != 0 || len(h.started) != 0 || h.quits != 0 {
		t.Fatalf("declined prompt acted: urls=%v started=%v quits=%d", h.openedURLs, h.started, h.quits)
	}
	h.answer = true
	h.tr.checkUpdates(t.Context(), manualCheck)
	if len(h.openedURLs) != 1 || h.openedURLs[0] != "https://github.com/o/r/releases/tag/padrelay-next-v2.0.1" {
		t.Fatalf("openedURLs = %v", h.openedURLs)
	}
	if len(h.started) != 0 || h.quits != 0 {
		t.Fatalf("should not download or quit for PadRelay 2: started=%v quits=%d", h.started, h.quits)
	}
}

func TestPostUpdateCheckOnlineAndOfflineFallback(t *testing.T) {
	// Online with PadRelay 2.0.1 published.
	h := newHarness(t, "v1.2.2", true)
	h.releaseTag = ""
	h.extraReleases = []map[string]any{nextReleaseEntry(h.srv.URL, "padrelay-next-v2.0.1")}
	h.answer = true
	h.tr.checkUpdates(t.Context(), postUpdateCheck)
	if len(h.boxes) != 1 || !strings.Contains(h.boxes[0], "updated to v1.2.2") || !strings.Contains(h.boxes[0], "PadRelay 2.0.1") {
		t.Fatalf("online post-update boxes = %v", h.boxes)
	}
	if len(h.openedURLs) != 1 || h.openedURLs[0] != "https://github.com/o/r/releases/tag/padrelay-next-v2.0.1" {
		t.Fatalf("online openedURLs = %v", h.openedURLs)
	}

	// Offline / HTTP 503 still notifies the user about PadRelay 2 and links to /releases.
	h2 := newHarness(t, "v1.2.2", true)
	h2.status = http.StatusServiceUnavailable
	h2.answer = true
	h2.tr.checkUpdates(t.Context(), postUpdateCheck)
	if len(h2.boxes) != 1 || !strings.Contains(h2.boxes[0], "updated to v1.2.2") || !strings.Contains(h2.boxes[0], "full rewrite in Rust") {
		t.Fatalf("offline post-update boxes = %v", h2.boxes)
	}
	if len(h2.openedURLs) != 1 || h2.openedURLs[0] != "https://github.com/o/r/releases" {
		t.Fatalf("offline openedURLs = %v", h2.openedURLs)
	}
}

func TestLegacyUpdateTakesPrecedenceOverNext(t *testing.T) {
	h := newHarness(t, "v1.2.1", true)
	h.releaseTag = "padrelay-v1.2.2"
	h.extraReleases = []map[string]any{nextReleaseEntry(h.srv.URL, "padrelay-next-v2.0.1")}
	h.answer = true
	h.tr.checkUpdates(t.Context(), manualCheck)
	if len(h.boxes) != 1 || h.boxes[0] != "PadRelay v1.2.2 is available. Update now?" {
		t.Fatalf("boxes = %v", h.boxes)
	}
	if len(h.started) != 1 || h.quits != 1 || len(h.openedURLs) != 0 {
		t.Fatalf("expected legacy installer launch: started=%v quits=%d urls=%v", h.started, h.quits, h.openedURLs)
	}
}
