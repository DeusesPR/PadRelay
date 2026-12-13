//go:build !windows

package input

func queryPnPAncestors(string) []string {
	return nil
}
