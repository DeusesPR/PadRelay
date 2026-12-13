package helper

import (
	"os"
	"path/filepath"
)

func GetOwnExecutablePath() (string, error) {
	runningPath, err := os.Executable()
	if err != nil {
		return "", err
	}

	if resolvedPath, err := filepath.EvalSymlinks(runningPath); err == nil {
		runningPath = resolvedPath
	}

	if absolutePath, err := filepath.Abs(runningPath); err == nil {
		runningPath = absolutePath
	}

	return runningPath, nil
}
