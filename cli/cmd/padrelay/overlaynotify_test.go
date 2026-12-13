package padrelay

import (
	"io"
	"net/http"
	"strings"
	"testing"
)

func TestOverlayNotifier(t *testing.T) {
	var got []bool
	n, err := newOverlayNotifier(func(open bool) { got = append(got, open) })
	if err != nil {
		t.Fatal(err)
	}
	go n.serve()
	defer n.close()

	post := func(url, body string) int {
		resp, err := http.Post(url, "text/plain", strings.NewReader(body))
		if err != nil {
			t.Fatal(err)
		}
		_, _ = io.Copy(io.Discard, resp.Body)
		resp.Body.Close()
		return resp.StatusCode
	}
	if c := post(n.url, "1"); c != http.StatusNoContent {
		t.Fatalf("open: %d", c)
	}
	if c := post(n.url, "0"); c != http.StatusNoContent {
		t.Fatalf("close: %d", c)
	}
	if c := post(n.url, "x"); c != http.StatusBadRequest {
		t.Fatalf("bad body: %d", c)
	}
	if c := post(n.url+"0", "1"); c != http.StatusNotFound && c != http.StatusMethodNotAllowed {
		t.Fatalf("wrong token must not match: %d", c)
	}
	if len(got) != 2 || !got[0] || got[1] {
		t.Fatalf("callbacks: %v", got)
	}
	resp, err := http.Get(n.url)
	if err != nil {
		t.Fatal(err)
	}
	resp.Body.Close()
	if resp.StatusCode == http.StatusOK || resp.StatusCode == http.StatusNoContent {
		t.Fatalf("GET must be rejected: %d", resp.StatusCode)
	}
}
