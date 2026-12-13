package main

import (
	"fmt"
	"io"
	"strings"

	"github.com/alecthomas/kong"
	"gopkg.in/yaml.v3"
)

// YAML settings can use dotted flags or nested sections. Keep values typed so
// Kong handles booleans, integer ranges, repeatable options and CLI precedence.
func yamlConfig(r io.Reader) (kong.Resolver, error) {
	var document map[string]any
	if err := yaml.NewDecoder(r).Decode(&document); err != nil {
		if err == io.EOF {
			return nil, nil
		}
		return nil, err
	}
	values := make(map[string]any)
	if err := indexYAML(values, "", document); err != nil {
		return nil, err
	}
	return kong.ResolverFunc(func(_ *kong.Context, _ *kong.Path, flag *kong.Flag) (any, error) {
		return values[yamlKey(flag.Name)], nil
	}), nil
}

// Accept wait-for-login, wait_for_login and waitForLogin in the same section.
func yamlKey(name string) string {
	return strings.ToLower(strings.ReplaceAll(strings.ReplaceAll(name, "-", ""), "_", ""))
}

func indexYAML(values map[string]any, prefix string, section map[string]any) error {
	for name, value := range section {
		path := prefix + name
		if child, ok := value.(map[string]any); ok {
			if err := indexYAML(values, path+".", child); err != nil {
				return err
			}
			continue
		}
		key := yamlKey(path)
		if _, exists := values[key]; exists {
			return fmt.Errorf("duplicate YAML setting %q", path)
		}
		values[key] = value
	}
	return nil
}
