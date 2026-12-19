package update

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"strings"
	"testing"
	"time"
)

func TestVersionCompare(t *testing.T) {
	for _, tc := range []struct {
		a, b string
		want int
	}{
		{"0.3.0", "0.3.0", 0},
		{"v0.3.1", "0.3.0", 1},
		{"0.3.0-dev", "0.3.0", -1},
		{"0.3.0-rc.2", "0.3.0-rc.10", -1},
		{"0.3.0-alpha", "0.3.0-alpha.1", -1},
		{"0.3.0-alpha.1", "0.3.0-beta", -1},
		{"0.3.0-1", "0.3.0-alpha", -1},
		{"1.0.0", "0.99.99", 1},
		{"0.3.0+build5", "0.3.0", 0},
	} {
		a, ok1 := ParseVersion(tc.a)
		b, ok2 := ParseVersion(tc.b)
		if !ok1 || !ok2 || a.Compare(b) != tc.want || b.Compare(a) != -tc.want {
			t.Errorf("%s vs %s: want %d", tc.a, tc.b, tc.want)
		}
	}
	for _, bad := range []string{"", "dev", "(devel)", "1.2", "1.2.x", "1.2.3-", "01.2.3", "v"} {
		if _, ok := ParseVersion(bad); ok {
			t.Errorf("%q should not parse", bad)
		}
	}
}

type fakeFeed struct {
	srv      *httptest.Server
	releases []release
	status   int
	ua       string
	path     string
	body     []byte
}

func newFeed(t *testing.T) *fakeFeed {
	f := &fakeFeed{status: 200, body: []byte("installer-bytes")}
	f.srv = httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/dl/"+AssetName {
			w.Write(f.body)
			return
		}
		f.ua, f.path = r.UserAgent(), r.URL.Path
		if f.status != 200 {
			http.Error(w, "nope", f.status)
			return
		}
		json.NewEncoder(w).Encode(f.releases)
	}))
	t.Cleanup(f.srv.Close)
	return f
}

func (f *fakeFeed) client(cur string) *Client {
	return &Client{Current: cur, Repo: "o/r", API: f.srv.URL, AllowHTTP: true}
}

func (f *fakeFeed) rel(tag string, draft bool, digest string) release {
	return release{TagName: tag, Draft: draft,
		Assets: []asset{{Name: AssetName, State: "uploaded", URL: f.srv.URL + "/dl/" + AssetName, Digest: digest, Size: int64(len(f.body))}}}
}

func sum(b []byte) string { h := sha256.Sum256(b); return "sha256:" + hex.EncodeToString(h[:]) }

func TestCheckSelectsNewestValidRelease(t *testing.T) {
	f := newFeed(t)
	preview := f.rel("padrelay-v1.2.0", false, sum(f.body))
	preview.Prerelease = true
	incomplete := f.rel("padrelay-v1.1.0", false, sum(f.body))
	incomplete.Assets[0].State = "starter"
	f.releases = []release{
		preview,
		incomplete,
		f.rel("padrelay-v0.9.0", true, ""),   // draft
		f.rel("v0.8.0", false, ""),           // wrong prefix
		f.rel("padrelay-vbanana", false, ""), // bad semver
		f.rel("padrelay-v0.3.0", false, ""),  // not newer
		f.rel("padrelay-v1.0.0-rc.1", false, sum(f.body)),
		f.rel("padrelay-v1.0.0+nightly", false, sum(f.body)),
		f.rel("padrelay-vv1.0.0", false, sum(f.body)),
		f.rel("padrelay-v1.0.0 ", false, sum(f.body)),
		f.rel("padrelay-v0.4.0", false, sum(f.body)),
		f.rel("padrelay-v0.3.5", false, ""),
		{TagName: "padrelay-v0.5.0", Assets: []asset{{Name: "other.zip"}}}, // no installer
	}
	c := f.client("v0.3.0")
	info, err := c.Check(t.Context())
	if err != nil || info == nil || info.Version != "0.4.0" || info.Digest == "" {
		t.Fatalf("got %+v, %v", info, err)
	}
	if f.ua != "PadRelay/0.3.0" || f.path != "/repos/o/r/releases" {
		t.Fatalf("ua=%q path=%q", f.ua, f.path)
	}
	// Up to date.
	if info, err := f.client("0.4.0").Check(t.Context()); info != nil || err != nil {
		t.Fatalf("up to date: %+v %v", info, err)
	}
	// A prerelease running build sees the final release.
	if info, _ := f.client("0.4.0-dev").Check(t.Context()); info == nil || info.Version != "0.4.0" {
		t.Fatalf("prerelease should update: %+v", info)
	}
}

func TestCheckRefusesUnverifiedInstaller(t *testing.T) {
	f := newFeed(t)
	for name, change := range map[string]func(*asset){
		"missing digest": func(a *asset) { a.Digest = "" },
		"bad digest":     func(a *asset) { a.Digest = "sha256:" + strings.Repeat("zz", 32) },
		"empty":          func(a *asset) { a.Size = 0 },
		"negative":       func(a *asset) { a.Size = -1 },
		"oversized":      func(a *asset) { a.Size = MaxInstallerSize + 1 },
		"wrong origin":   func(a *asset) { a.URL = "https://example.org/installer" },
	} {
		t.Run(name, func(t *testing.T) {
			f.releases = []release{
				f.rel("padrelay-v1.0.0", false, sum(f.body)),
				f.rel("padrelay-v1.1.0", false, sum(f.body)),
			}
			change(&f.releases[1].Assets[0])
			if info, err := f.client("0.4.1").Check(t.Context()); err == nil || info != nil {
				t.Fatalf("offered %+v, err %v", info, err)
			}
		})
	}
}

func TestDevBuildNeverUpdates(t *testing.T) {
	f := newFeed(t)
	f.releases = []release{f.rel("padrelay-v9.9.9", false, sum(f.body))}
	for _, v := range []string{"", "dev", "(devel)", "garbage"} {
		c := f.client(v)
		if c.Enabled() {
			t.Errorf("%q enabled", v)
		}
		if info, err := c.Check(t.Context()); info != nil || err != nil {
			t.Errorf("%q: %+v %v", v, info, err)
		}
	}
}

func TestHTTPFailuresAreErrors(t *testing.T) {
	f := newFeed(t)
	for _, code := range []int{404, 403, 500} {
		f.status = code
		info, err := f.client("0.3.0").Check(t.Context())
		if info != nil || err == nil || !strings.Contains(err.Error(), "HTTP") {
			t.Errorf("%d: %+v %v", code, info, err)
		}
	}
	f.status = 200
	f.releases = nil
	if _, err := (&Client{Current: "0.3.0", Repo: "../x", API: f.srv.URL}).Check(t.Context()); err == nil {
		t.Error("bad repo accepted")
	}
}

func TestDownloadVerifiesDigest(t *testing.T) {
	f := newFeed(t)
	c := f.client("0.3.0")
	dir := t.TempDir()
	f.releases = []release{f.rel("padrelay-v1.0.0", false, sum(f.body))}
	good, err := c.Check(t.Context())
	if err != nil || good == nil {
		t.Fatalf("check: %+v, %v", good, err)
	}
	path, err := c.Download(t.Context(), good, dir)
	if err != nil {
		t.Fatal(err)
	}
	if data, _ := os.ReadFile(path); string(data) != string(f.body) {
		t.Fatal("content differs")
	}

	bad := *good
	bad.Digest = parseDigest(sum([]byte("other")))
	if p, err := c.Download(t.Context(), &bad, dir); err == nil || !strings.Contains(err.Error(), "mismatch") || p != "" {
		t.Fatalf("mismatch accepted: %q %v", p, err)
	}
	missing := *good
	missing.Digest = ""
	if _, err := c.Download(t.Context(), &missing, dir); err == nil || !strings.Contains(err.Error(), "digest") {
		t.Fatalf("missing digest accepted: %v", err)
	}
	missing.Digest = strings.Repeat("zz", 32)
	if _, err := c.Download(t.Context(), &missing, dir); err == nil || !strings.Contains(err.Error(), "digest") {
		t.Fatalf("malformed digest accepted: %v", err)
	}
	// Failed downloads leave nothing behind but the one good directory.
	entries, _ := os.ReadDir(dir)
	if len(entries) != 1 {
		t.Fatalf("leftovers: %d", len(entries))
	}
}

func TestParseDigest(t *testing.T) {
	h := strings.Repeat("ab", 32)
	if parseDigest("sha256:"+strings.ToUpper(h)) != h {
		t.Error("case")
	}
	for _, bad := range []string{"", "sha1:" + h, "sha256:abc", "sha256:" + strings.Repeat("zz", 32), h} {
		if parseDigest(bad) != "" {
			t.Errorf("%q accepted", bad)
		}
	}
}

func TestDownloadSizeCap(t *testing.T) {
	body := []byte("unexpected size")
	var chunked bool
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if chunked {
			w.(http.Flusher).Flush() // forces chunked, no Content-Length
		}
		w.Write(body)
	}))
	defer srv.Close()
	c := &Client{Current: "0.3.0", Repo: "o/r", API: srv.URL, AllowHTTP: true}
	info := &Info{Version: "1.0.0", Tag: "padrelay-v1.0.0", URL: srv.URL, Digest: parseDigest(sum(body))}
	for _, ch := range []bool{false, true} {
		chunked = ch
		for _, size := range []int64{1, int64(len(body) + 1)} {
			info.Size = size
			dir := t.TempDir()
			_, err := c.Download(t.Context(), info, dir)
			if err == nil || !strings.Contains(err.Error(), "size mismatch") {
				t.Fatalf("chunked=%v size=%d: %v", ch, size, err)
			}
			if e, _ := os.ReadDir(dir); len(e) != 0 {
				t.Fatal("invalid file left behind")
			}
		}
	}
	// Declared size alone is enough to refuse.
	info.Size = MaxInstallerSize + 1
	if _, err := c.Download(t.Context(), info, t.TempDir()); err == nil || !strings.Contains(err.Error(), "limit") {
		t.Fatal("declared size accepted")
	}
}

func TestHTTPSOnlyWithoutOverride(t *testing.T) {
	f := newFeed(t)
	c := f.client("0.3.0")
	c.AllowHTTP = false
	info := &Info{Version: "1.0.0", Tag: "padrelay-v1.0.0", URL: f.srv.URL + "/dl/" + AssetName, Digest: parseDigest(sum(f.body)), Size: int64(len(f.body))}
	if _, err := c.Download(t.Context(), info, t.TempDir()); err == nil {
		t.Fatalf("plain http accepted: %v", err)
	}
	// Redirect from https-allowed host to http is refused.
	tls := httptest.NewTLSServer(http.RedirectHandler(f.srv.URL+"/dl/"+AssetName, 302))
	defer tls.Close()
	c.API = tls.URL
	info.URL = tls.URL
	c.DownloadHTTP = tls.Client()
	if _, err := c.Download(t.Context(), info, t.TempDir()); err == nil || !strings.Contains(err.Error(), "redirect") {
		t.Fatalf("downgrade redirect accepted: %v", err)
	}
}

type fakeTransport func(*http.Request) (*http.Response, error)

func (fn fakeTransport) RoundTrip(r *http.Request) (*http.Response, error) { return fn(r) }

// Exercise the public URLs and redirect handling without making network calls.
func TestStableGitHubFeed(t *testing.T) {
	t.Setenv(EnvRepo, "")
	t.Setenv(EnvAPI, "")
	c := New("v0.4.1")
	const (
		repo = "DeusesPR/PadRelay"
		link = "https://github.com/" + repo + "/releases/download/padrelay-v1.0.0/PadRelay-Setup-x64.exe"
		body = "test data"
	)
	a := asset{Name: AssetName, URL: link, Digest: sum([]byte(body)), Size: int64(len(body)), State: "uploaded"}
	assetHost := "https://release-assets.githubusercontent.com/github-production-release-asset/123?sig=placeholder"
	var requests int
	mock := &http.Client{Transport: fakeTransport(func(r *http.Request) (*http.Response, error) {
		requests++
		resp := &http.Response{StatusCode: 200, Header: make(http.Header), Body: http.NoBody, Request: r}
		switch r.URL.String() {
		case "https://api.github.com/repos/" + repo + "/releases?per_page=30":
			doc, err := json.Marshal([]release{{TagName: "padrelay-v1.0.0", Assets: []asset{a}}})
			if err != nil {
				t.Fatal(err)
			}
			resp.Body = io.NopCloser(strings.NewReader(string(doc)))
			resp.ContentLength = int64(len(doc))
		case link:
			resp.StatusCode = http.StatusFound
			resp.Header.Set("Location", assetHost)
		case "https://release-assets.githubusercontent.com/github-production-release-asset/123?sig=placeholder":
			resp.Body = io.NopCloser(strings.NewReader(body))
			resp.ContentLength = int64(len(body))
		default:
			t.Fatalf("unexpected request %s", r.URL)
		}
		return resp, nil
	})}
	c.HTTP, c.DownloadHTTP = mock, mock
	info, err := c.Check(t.Context())
	if err != nil || info == nil || info.Version != "1.0.0" || info.URL != link || requests != 1 {
		t.Fatalf("check: %+v, err %v, requests %d", info, err, requests)
	}
	path, err := c.Download(t.Context(), info, t.TempDir())
	if err != nil || requests != 3 {
		t.Fatalf("download: %v, requests %d", err, requests)
	}
	if data, err := os.ReadFile(path); err != nil || string(data) != body {
		t.Fatalf("unexpected content %q, err %v", data, err)
	}

	assetHost = "https://example.org/path?sig=placeholder"
	if _, err := c.Download(t.Context(), info, t.TempDir()); err == nil || !strings.Contains(err.Error(), "redirect") || strings.Contains(err.Error(), "placeholder") {
		t.Fatalf("wrong redirect result: %v", err)
	}
	if requests != 4 || mock.CheckRedirect != nil {
		t.Fatal("followed an untrusted redirect or changed caller's HTTP client")
	}
	for _, bad := range []string{
		strings.Replace(link, repo, "other/repo", 1),
		strings.Replace(link, "1.0.0", "1.0.1", 1),
		strings.Replace(link, "github.com", "github.com.example.org", 1),
		strings.Replace(link, "github.com", "user@github.com", 1),
		strings.Replace(link, "github.com", "github.com:443", 1),
		strings.Replace(link, "https:", "http:", 1),
		strings.Replace(link, "PadRelay-Setup", "Other-Setup", 1),
		strings.Replace(link, "/releases/", "/%2E%2E/releases/", 1),
		link + "?other", link + "#fragment", assetHost,
	} {
		a.URL = bad
		if got, err := c.Check(t.Context()); err == nil || got != nil {
			t.Errorf("offered unsafe release %+v, err %v", got, err)
		}
		tampered := *info
		tampered.URL = bad
		before := requests
		if _, err := c.Download(t.Context(), &tampered, t.TempDir()); err == nil || requests != before {
			t.Errorf("accepted modified link %q", bad)
		}
	}
}

func TestRestrictedFeedAndRedirects(t *testing.T) {
	c := &Client{Current: "1.0.0", Repo: DefaultRepo, API: defaultAPI}
	for _, bad := range []string{
		"http://release-assets.githubusercontent.com/file",
		"https://release-assets.githubusercontent.com.example.org/file",
		"https://release-assets.githubusercontent.com:8443/file",
		"https://user@objects.githubusercontent.com/file",
		"https://raw.githubusercontent.com/file",
		"https://github.com/another/project",
		"https://127.0.0.1/admin",
	} {
		u, err := url.Parse(bad)
		if err != nil || c.allowRedirect(u) {
			t.Errorf("bad redirect %q, err %v", bad, err)
		}
	}
	c.AllowHTTP = true
	for _, bad := range []string{
		"http://api.github.com", "https://api.github.com.example.org", "http://example.org",
		"http://localhost.example.org", "http://user@127.0.0.1", "file://localhost",
		"https://127.0.0.1/#fragment", "http://127.0.0.1?path=1",
	} {
		c.API = bad
		if err := c.validateFeed(); err == nil {
			t.Errorf("accepted test API %q", bad)
		}
	}
	f := newFeed(t)
	redirect := httptest.NewServer(http.RedirectHandler(f.srv.URL, http.StatusFound))
	defer redirect.Close()
	c.API = redirect.URL
	if _, err := c.Check(t.Context()); err == nil || f.path != "" {
		t.Fatalf("followed release feed redirect: path %q err %v", f.path, err)
	}
}

func TestNewReadsEnvironment(t *testing.T) {
	t.Setenv(EnvRepo, "")
	t.Setenv(EnvAPI, "")
	c := New("v0.3.0")
	if c.Repo != DefaultRepo || c.API != "https://api.github.com" || c.AllowHTTP {
		t.Fatalf("%+v", c)
	}
	t.Setenv(EnvRepo, "me/fork")
	t.Setenv(EnvAPI, "http://127.0.0.1:1234/")
	c = New("v0.3.0")
	if c.Repo != "me/fork" || c.API != "http://127.0.0.1:1234" || !c.AllowHTTP {
		t.Fatalf("%+v", c)
	}
}

func TestDueThrottle(t *testing.T) {
	now := time.Date(2026, 12, 12, 12, 0, 0, 0, time.UTC)
	for _, tc := range []struct {
		last time.Time
		want bool
	}{
		{time.Time{}, true},
		{now.Add(-23 * time.Hour), false},
		{now.Add(-24 * time.Hour), true},
		{now.Add(-48 * time.Hour), true},
		{now.Add(time.Hour), true}, // clock moved back
	} {
		if got := Due(tc.last, now); got != tc.want {
			t.Errorf("last=%v got %v", tc.last, got)
		}
	}
}

func TestCheckHonoursContext(t *testing.T) {
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { <-r.Context().Done() }))
	defer srv.Close()
	ctx, cancel := context.WithTimeout(t.Context(), 50*time.Millisecond)
	defer cancel()
	if _, err := (&Client{Current: "0.3.0", Repo: "o/r", API: srv.URL, AllowHTTP: true}).Check(ctx); err == nil {
		t.Fatal("expected timeout")
	}
}

func (f *fakeFeed) nextRel(tag string, draft, pre bool, name, digest string) release {
	return release{
		TagName: tag, Draft: draft, Prerelease: pre,
		Assets: []asset{{Name: name, State: "uploaded", URL: f.srv.URL + "/dl/" + name, Digest: digest, Size: int64(len(f.body))}},
	}
}

func TestStableNextTag(t *testing.T) {
	for _, tc := range []struct {
		tag  string
		want string
		ok   bool
	}{
		{"padrelay-next-v2.0.1", "2.0.1", true},
		{"padrelay-next-2.0.2", "2.0.2", true},
		{"padrelay-next-vv2.0.0", "", false},
		{"padrelay-next-v2.0.0-rc.1", "", false},
		{"padrelay-next-v2.0.0+meta", "", false},
		{"padrelay-next-v", "", false},
		{"padrelay-v2.0.1", "", false},
		{"linux-v2.0.1", "", false},
	} {
		v, ok := stableNextTag(tc.tag)
		if ok != tc.ok || (ok && v.String() != tc.want) {
			t.Errorf("stableNextTag(%q) = (%v, %t), want (%q, %t)", tc.tag, v, ok, tc.want, tc.ok)
		}
	}
}

func TestCheckAllFindsLegacyAndNext(t *testing.T) {
	f := newFeed(t)
	goodDigest := sum(f.body)
	badOrigin := f.nextRel("padrelay-next-v9.9.9", false, false, NextAssetName, goodDigest)
	badOrigin.Assets[0].URL = "https://example.org/evil.exe"
	badDigest := f.nextRel("padrelay-next-v8.0.0", false, false, NextAssetName, "sha256:bad")
	badSize := f.nextRel("padrelay-next-v7.0.0", false, false, NextAssetName, goodDigest)
	badSize.Assets[0].Size = 0
	notUploaded := f.nextRel("padrelay-next-v6.0.0", false, false, NextAssetName, goodDigest)
	notUploaded.Assets[0].State = "starter"
	f.releases = []release{
		f.nextRel("padrelay-next-v3.0.0", true, false, NextAssetName, goodDigest),
		f.nextRel("padrelay-next-v2.1.0-rc.1", false, true, NextAssetName, goodDigest),
		f.nextRel("padrelay-next-vv2.5.0", false, false, NextAssetName, goodDigest),
		f.nextRel("padrelay-next-v2.4.0", false, false, AssetName, goodDigest),
		badOrigin,
		badDigest,
		badSize,
		notUploaded,
		f.nextRel("padrelay-next-v2.0.0", false, false, NextAssetName, goodDigest),
		f.nextRel("padrelay-next-2.0.2", false, false, NextAssetName, goodDigest),
		f.rel("padrelay-v1.2.2", false, goodDigest),
	}

	// Older Legacy client sees both Legacy 1.2.2 and PadRelay 2.0.2 in one request.
	res, err := f.client("v1.2.1").CheckAll(t.Context())
	if err != nil {
		t.Fatalf("CheckAll returned error: %v", err)
	}
	if res.Legacy == nil || res.Legacy.Version != "1.2.2" {
		t.Fatalf("legacy = %+v, want 1.2.2", res.Legacy)
	}
	if res.Next == nil || res.Next.Version != "2.0.2" || res.Next.Tag != "padrelay-next-2.0.2" ||
		res.Next.PageURL != "https://github.com/o/r/releases/tag/padrelay-next-2.0.2" {
		t.Fatalf("next = %+v", res.Next)
	}

	// Current Legacy client sees Legacy=nil and Next=2.0.2.
	res, err = f.client("v1.2.2").CheckAll(t.Context())
	if err != nil || res.Legacy != nil || res.Next == nil || res.Next.Version != "2.0.2" {
		t.Fatalf("current legacy CheckAll: %+v, err=%v", res, err)
	}
}

func TestCheckAllCanonicalGitHubNextURL(t *testing.T) {
	t.Setenv(EnvRepo, "")
	t.Setenv(EnvAPI, "")
	c := New("v1.2.2")
	const (
		repo = "DeusesPR/PadRelay"
		tag  = "padrelay-next-v2.0.1"
		link = "https://github.com/" + repo + "/releases/download/" + tag + "/" + NextAssetName
		body = "next installer"
	)
	validAsset := asset{Name: NextAssetName, URL: link, Digest: sum([]byte(body)), Size: int64(len(body)), State: "uploaded"}
	badAsset := validAsset
	badAsset.URL = "https://github.com/other/repo/releases/download/" + tag + "/" + NextAssetName
	c.HTTP = &http.Client{Transport: fakeTransport(func(r *http.Request) (*http.Response, error) {
		doc, err := json.Marshal([]release{
			{TagName: "padrelay-next-v9.0.0", Assets: []asset{badAsset}},
			{TagName: tag, Assets: []asset{validAsset}},
		})
		if err != nil {
			t.Fatal(err)
		}
		return &http.Response{
			StatusCode:    http.StatusOK,
			Header:        make(http.Header),
			Body:          io.NopCloser(strings.NewReader(string(doc))),
			ContentLength: int64(len(doc)),
			Request:       r,
		}, nil
	})}
	res, err := c.CheckAll(t.Context())
	if err != nil {
		t.Fatalf("CheckAll error: %v", err)
	}
	if res.Legacy != nil {
		t.Fatalf("unexpected legacy update: %+v", res.Legacy)
	}
	if res.Next == nil || res.Next.Version != "2.0.1" || res.Next.Tag != tag ||
		res.Next.PageURL != "https://github.com/"+repo+"/releases/tag/"+tag {
		t.Fatalf("unexpected next release: %+v", res.Next)
	}
}
