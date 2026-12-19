// Package update is PadRelay's small, on-demand update checker. It performs one
// HTTP request per check and keeps no goroutines, timers or caches alive.
package update

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/netip"
	"net/url"
	"os"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
	"time"
)

const (
	// DefaultRepo is the public repository for stable Windows releases.
	DefaultRepo = "DeusesPR/PadRelay"
	// EnvRepo overrides DefaultRepo.
	EnvRepo = "PADRELAY_UPDATE_REPO"
	// EnvAPI allows a loopback test server to stand in for GitHub.
	EnvAPI = "PADRELAY_UPDATE_API"

	defaultAPI = "https://api.github.com"
	// TagPrefix precedes the semantic version in release tags.
	TagPrefix = "padrelay-v"
	// AssetName is the installer asset attached to each release.
	AssetName = "PadRelay-Setup-x64.exe"
	// NextTagPrefix precedes the version in PadRelay 2 (Rust) release tags.
	NextTagPrefix = "padrelay-next-"
	// NextAssetName is the Windows installer asset attached to PadRelay 2 releases.
	NextAssetName = "PadRelay-Next-Setup-x64.exe"
	// MaxInstallerSize caps downloads.
	MaxInstallerSize = 100 << 20
	// CheckInterval is the minimum time between automatic checks.
	CheckInterval = 24 * time.Hour

	apiTimeout      = 10 * time.Second
	downloadTimeout = 10 * time.Minute
	maxAPIBody      = 4 << 20
)

var repoPattern = regexp.MustCompile(`^[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$`)

// Info describes an available update.
type Info struct {
	Version string // without prefix, e.g. "0.3.1"
	Tag     string
	URL     string // installer download URL
	Digest  string // lowercase hex SHA-256 from the release
	Size    int64
}

// NextRelease describes a published PadRelay 2 (Rust) Windows release.
type NextRelease struct {
	Version string // without prefix, e.g. "2.0.1"
	Tag     string
	PageURL string // canonical GitHub release page URL
}

// Result contains the newest applicable Legacy update and newest PadRelay 2 release.
type Result struct {
	Legacy *Info
	Next   *NextRelease
}

// Client checks for and downloads updates.
type Client struct {
	// Current is the running version, as set by -ldflags. Empty or unparseable
	// versions (development builds) never see updates.
	Current string
	Repo    string // owner/repo
	API     string // base URL, no trailing slash
	// AllowHTTP permits HTTP on the configured loopback test server only.
	AllowHTTP bool
	// HTTP is used for the API request. Nil means a client with a 10 s timeout.
	HTTP *http.Client
	// DownloadHTTP is used for the installer. Nil means a default client.
	DownloadHTTP *http.Client
}

// New builds a Client for the running version from the environment.
func New(current string) *Client {
	c := &Client{Current: current, Repo: DefaultRepo, API: defaultAPI}
	if r := strings.TrimSpace(os.Getenv(EnvRepo)); r != "" {
		c.Repo = r
	}
	if a := strings.TrimRight(strings.TrimSpace(os.Getenv(EnvAPI)), "/"); a != "" {
		c.API = a
		c.AllowHTTP = strings.HasPrefix(a, "http://")
	}
	return c
}

func (c *Client) userAgent() string {
	v := strings.TrimPrefix(c.Current, "v")
	if v == "" {
		v = "dev"
	}
	return "PadRelay/" + v
}

// Enabled reports whether this build can see updates at all.
func (c *Client) Enabled() bool {
	_, ok := ParseVersion(c.Current)
	return ok
}

type release struct {
	TagName    string  `json:"tag_name"`
	Draft      bool    `json:"draft"`
	Prerelease bool    `json:"prerelease"`
	Assets     []asset `json:"assets"`
}

type asset struct {
	Name   string `json:"name"`
	State  string `json:"state"`
	URL    string `json:"browser_download_url"`
	Digest string `json:"digest"`
	Size   int64  `json:"size"`
}

func (c *Client) validateFeed() error {
	owner, repo, _ := strings.Cut(c.Repo, "/")
	if !repoPattern.MatchString(c.Repo) || strings.Contains(c.Repo, "..") || owner == "." || repo == "." {
		return fmt.Errorf("invalid update repository %q", c.Repo)
	}
	if c.API == defaultAPI {
		return nil
	}
	u, err := url.Parse(c.API)
	if err != nil || u.Scheme+"://"+u.Host != c.API {
		return errors.New("invalid update API origin")
	}
	if u.Scheme != "https" && !(u.Scheme == "http" && c.AllowHTTP) {
		return errors.New("update API requires HTTPS")
	}
	addr, _ := netip.ParseAddr(u.Hostname())
	if !addr.IsLoopback() && u.Hostname() != "localhost" {
		return errors.New("test update API must use loopback")
	}
	return nil
}

// ReleasesPageURL returns the canonical GitHub releases page for the client's repository.
func (c *Client) ReleasesPageURL() string {
	repo := DefaultRepo
	if c.Repo != "" && c.validateFeed() == nil {
		repo = c.Repo
	}
	return "https://github.com/" + repo + "/releases"
}

// Check returns the newest release newer than the running version, or nil
// when PadRelay is up to date (or is a development build).
func (c *Client) Check(ctx context.Context) (*Info, error) {
	res, err := c.CheckAll(ctx)
	if err != nil {
		return nil, err
	}
	return res.Legacy, nil
}

// CheckAll inspects the release feed once for both a newer PadRelay Legacy
// installer and the newest published PadRelay 2 (Rust) release.
func (c *Client) CheckAll(ctx context.Context) (*Result, error) {
	cur, ok := ParseVersion(c.Current)
	if !ok {
		return &Result{}, nil
	}
	if err := c.validateFeed(); err != nil {
		return nil, err
	}
	hc := c.HTTP
	if hc == nil {
		hc = &http.Client{Timeout: apiTimeout}
	}
	ctx, cancel := context.WithTimeout(ctx, apiTimeout)
	defer cancel()
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, c.API+"/repos/"+c.Repo+"/releases?per_page=30", nil)
	if err != nil {
		return nil, err
	}
	req.Header.Set("User-Agent", c.userAgent())
	req.Header.Set("Accept", "application/vnd.github+json")
	// The API supplies both the link and the digest. A redirect must not
	// silently change which repository or server we trust for either.
	cc := *hc
	cc.CheckRedirect = func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }
	resp, err := cc.Do(req)
	if err != nil {
		return nil, fmt.Errorf("release list request: %w", err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return nil, fmt.Errorf("release list returned HTTP %d", resp.StatusCode)
	}
	body, err := io.ReadAll(io.LimitReader(resp.Body, maxAPIBody+1))
	if err != nil {
		return nil, fmt.Errorf("read release list: %w", err)
	}
	if len(body) > maxAPIBody {
		return nil, errors.New("release list exceeds size limit")
	}
	var releases []release
	if err := json.Unmarshal(body, &releases); err != nil {
		return nil, fmt.Errorf("parse release list: %w", err)
	}
	info := selectRelease(releases, cur)
	if info != nil {
		if err := c.validateInstaller(info); err != nil {
			return nil, err
		}
	}
	return &Result{Legacy: info, Next: c.selectNextRelease(releases)}, nil
}

// Stable tags are exactly padrelay-vX.Y.Z. ParseVersion also accepts development
// versions, build metadata and a leading v for the running application.
func stableTag(tag string) (Version, bool) {
	s, ok := strings.CutPrefix(tag, TagPrefix)
	if !ok {
		return Version{}, false
	}
	v, ok := ParseVersion(s)
	return v, ok && len(v.Pre) == 0 && v.String() == s
}

// stableNextTag accepts padrelay-next-X.Y.Z and padrelay-next-vX.Y.Z (no prerelease or build metadata).
func stableNextTag(tag string) (Version, bool) {
	s, ok := strings.CutPrefix(tag, NextTagPrefix)
	if !ok {
		return Version{}, false
	}
	if strings.HasPrefix(s, "v") {
		if len(s) < 2 || s[1] < '0' || s[1] > '9' {
			return Version{}, false
		}
		s = s[1:]
	}
	v, ok := ParseVersion(s)
	return v, ok && len(v.Pre) == 0 && v.String() == s
}

// selectNextRelease picks the newest valid published PadRelay 2 release.
// Invalid or unverified PadRelay 2 entries are skipped so they never fail a Legacy check.
func (c *Client) selectNextRelease(releases []release) *NextRelease {
	var best *NextRelease
	var bestV Version
	for _, r := range releases {
		if r.Draft || r.Prerelease {
			continue
		}
		v, ok := stableNextTag(r.TagName)
		if !ok || (best != nil && v.Compare(bestV) <= 0) {
			continue
		}
		for _, a := range r.Assets {
			if a.Name != NextAssetName || (a.State != "" && a.State != "uploaded") {
				continue
			}
			if a.Size <= 0 || a.Size > MaxInstallerSize || parseDigest(a.Digest) == "" {
				continue
			}
			if c.API == defaultAPI {
				base, ok := strings.CutSuffix(a.URL, "/releases/download/"+r.TagName+"/"+NextAssetName)
				if !ok || !strings.EqualFold(base, "https://github.com/"+c.Repo) {
					continue
				}
			} else if u, err := url.Parse(a.URL); err != nil || !c.sameAPIOrigin(u) {
				continue
			}
			best, bestV = &NextRelease{
				Version: v.String(),
				Tag:     r.TagName,
				PageURL: "https://github.com/" + c.Repo + "/releases/tag/" + r.TagName,
			}, v
			break
		}
	}
	return best
}

// selectRelease picks the newest stable installer newer than cur.
func selectRelease(releases []release, cur Version) *Info {
	var best *Info
	var bestV Version
	for _, r := range releases {
		if r.Draft || r.Prerelease {
			continue
		}
		v, ok := stableTag(r.TagName)
		if !ok || v.Compare(cur) <= 0 || (best != nil && v.Compare(bestV) <= 0) {
			continue
		}
		for _, a := range r.Assets {
			if a.Name != AssetName || (a.State != "" && a.State != "uploaded") {
				continue
			}
			best, bestV = &Info{
				Version: v.String(), Tag: r.TagName, URL: a.URL,
				Digest: parseDigest(a.Digest), Size: a.Size,
			}, v
			break
		}
	}
	return best
}

func parseDigest(s string) string {
	h, ok := strings.CutPrefix(strings.ToLower(strings.TrimSpace(s)), "sha256:")
	if !ok || !validDigest(h) {
		return ""
	}
	return h
}

func validDigest(h string) bool {
	if len(h) != sha256.Size*2 {
		return false
	}
	_, err := hex.DecodeString(h)
	return err == nil
}

// Validate before offering an update and again when the user accepts it.
func (c *Client) validateInstaller(info *Info) error {
	if info == nil || info.URL == "" {
		return errors.New("no installer to download")
	}
	if !validDigest(info.Digest) {
		return errors.New("release has no valid SHA-256 digest")
	}
	if info.Size <= 0 || info.Size > MaxInstallerSize {
		return fmt.Errorf("installer size %d outside the 1 to %d byte limit", info.Size, MaxInstallerSize)
	}
	v, ok := stableTag(info.Tag)
	if !ok || v.String() != info.Version {
		return errors.New("invalid installer version")
	}
	if c.API == defaultAPI {
		// Match the whole link, including its repository, tag and filename.
		base, ok := strings.CutSuffix(info.URL, "/releases/download/"+info.Tag+"/"+AssetName)
		if !ok || !strings.EqualFold(base, "https://github.com/"+c.Repo) {
			return errors.New("installer URL does not match the GitHub release")
		}
	} else if u, err := url.Parse(info.URL); err != nil || !c.sameAPIOrigin(u) {
		return errors.New("installer URL does not match the test server")
	}
	return nil
}

func (c *Client) sameAPIOrigin(u *url.URL) bool {
	return u.User == nil && u.Fragment == "" && u.Scheme+"://"+u.Host == c.API
}

func (c *Client) allowRedirect(u *url.URL) bool {
	if c.API != defaultAPI {
		return c.sameAPIOrigin(u)
	}
	// GitHub redirects the public asset link to a time-limited CDN URL.
	if u.Scheme != "https" || u.User != nil || u.Fragment != "" {
		return false
	}
	switch u.Host {
	case "release-assets.githubusercontent.com", "objects.githubusercontent.com",
		"objects-origin.githubusercontent.com", "github-releases.githubusercontent.com":
		return true
	}
	return false
}

// Download fetches the installer into a new directory under dir (the system
// temp directory when empty), verifies its SHA-256 and returns its path.
func (c *Client) Download(ctx context.Context, info *Info, dir string) (string, error) {
	if err := c.validateFeed(); err != nil {
		return "", err
	}
	if err := c.validateInstaller(info); err != nil {
		return "", err
	}
	hc := c.DownloadHTTP
	if hc == nil {
		hc = &http.Client{}
	}
	// Copy so the redirect policy never leaks into a caller's client.
	cc := *hc
	cc.CheckRedirect = func(r *http.Request, via []*http.Request) error {
		if len(via) >= 5 {
			return errors.New("too many redirects")
		}
		if !c.allowRedirect(r.URL) {
			return errors.New("refusing untrusted download redirect")
		}
		if hc.CheckRedirect != nil {
			return hc.CheckRedirect(r, via)
		}
		return nil
	}
	ctx, cancel := context.WithTimeout(ctx, downloadTimeout)
	defer cancel()
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, info.URL, nil)
	if err != nil {
		return "", err
	}
	req.Header.Set("User-Agent", c.userAgent())
	resp, err := cc.Do(req)
	if err != nil {
		// Do not put GitHub's temporary signed URLs in the application log.
		if e, ok := err.(*url.Error); ok {
			err = e.Err
		}
		return "", fmt.Errorf("download: %w", err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return "", fmt.Errorf("download returned HTTP %d", resp.StatusCode)
	}
	if resp.ContentLength >= 0 && resp.ContentLength != info.Size {
		return "", fmt.Errorf("installer size mismatch: got %d bytes, expected %d", resp.ContentLength, info.Size)
	}
	work, err := os.MkdirTemp(dir, "padrelay-update-")
	if err != nil {
		return "", err
	}
	path := filepath.Join(work, AssetName)
	if err := writeVerified(path, resp.Body, info); err != nil {
		_ = os.RemoveAll(work)
		return "", err
	}
	return path, nil
}

func writeVerified(path string, r io.Reader, info *Info) error {
	part := path + ".part"
	f, err := os.OpenFile(part, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0o600)
	if err != nil {
		return err
	}
	h := sha256.New()
	n, err := io.Copy(io.MultiWriter(f, h), io.LimitReader(r, info.Size+1))
	if cerr := f.Close(); err == nil {
		err = cerr
	}
	if err != nil {
		return fmt.Errorf("download: %w", err)
	}
	if n != info.Size {
		return fmt.Errorf("installer size mismatch: expected %d bytes", info.Size)
	}
	if got := hex.EncodeToString(h.Sum(nil)); !strings.EqualFold(got, info.Digest) {
		return fmt.Errorf("SHA-256 mismatch: got %s, release says %s", got, info.Digest)
	}
	return os.Rename(part, path)
}

// Due reports whether an automatic check may run. last is the time of the
// previous attempt (zero if never). A last time in the future (clock change)
// counts as due.
func Due(last, now time.Time) bool {
	return last.IsZero() || now.Before(last) || now.Sub(last) >= CheckInterval
}

// Version is a semantic version.
type Version struct {
	Major, Minor, Patch uint64
	Pre                 []string
}

// ParseVersion parses "v1.2.3", "1.2.3-rc.1" or "1.2.3+meta". Build metadata
// is ignored. The "dev" placeholder and empty strings do not parse.
func ParseVersion(s string) (Version, bool) {
	s = strings.TrimPrefix(strings.TrimSpace(s), "v")
	s, _, _ = strings.Cut(s, "+")
	core, pre, hasPre := strings.Cut(s, "-")
	parts := strings.Split(core, ".")
	if len(parts) != 3 {
		return Version{}, false
	}
	var n [3]uint64
	for i, p := range parts {
		v, err := strconv.ParseUint(p, 10, 32)
		if err != nil || p == "" || (len(p) > 1 && p[0] == '0') {
			return Version{}, false
		}
		n[i] = v
	}
	v := Version{Major: n[0], Minor: n[1], Patch: n[2]}
	if hasPre {
		if pre == "" {
			return Version{}, false
		}
		v.Pre = strings.Split(pre, ".")
		for _, id := range v.Pre {
			if id == "" {
				return Version{}, false
			}
		}
	}
	return v, true
}

func (v Version) String() string {
	s := fmt.Sprintf("%d.%d.%d", v.Major, v.Minor, v.Patch)
	if len(v.Pre) > 0 {
		s += "-" + strings.Join(v.Pre, ".")
	}
	return s
}

// Compare returns -1, 0 or 1 following semver precedence.
func (v Version) Compare(o Version) int {
	for _, p := range [][2]uint64{{v.Major, o.Major}, {v.Minor, o.Minor}, {v.Patch, o.Patch}} {
		if p[0] != p[1] {
			if p[0] < p[1] {
				return -1
			}
			return 1
		}
	}
	switch {
	case len(v.Pre) == 0 && len(o.Pre) == 0:
		return 0
	case len(v.Pre) == 0:
		return 1
	case len(o.Pre) == 0:
		return -1
	}
	for i := 0; i < len(v.Pre) && i < len(o.Pre); i++ {
		if c := comparePre(v.Pre[i], o.Pre[i]); c != 0 {
			return c
		}
	}
	switch {
	case len(v.Pre) < len(o.Pre):
		return -1
	case len(v.Pre) > len(o.Pre):
		return 1
	}
	return 0
}

func comparePre(a, b string) int {
	an, aerr := strconv.ParseUint(a, 10, 64)
	bn, berr := strconv.ParseUint(b, 10, 64)
	switch {
	case aerr == nil && berr == nil:
		if an < bn {
			return -1
		} else if an > bn {
			return 1
		}
		return 0
	case aerr == nil:
		return -1
	case berr == nil:
		return 1
	}
	return strings.Compare(a, b)
}
