// Command sigbench-go complements bench/sigbench:
//
//	go run . wasm <module.wasm> <dir> [args...]  run a wasip1 build under wazero (as muxl/go does), <dir> mounted at /fx
//	go run . host                                time Go signing primitives for muxl's host-callback path
package main

import (
	"context"
	"crypto/rand"
	"errors"
	"fmt"
	"os"

	"github.com/tetratelabs/wazero"
	"github.com/tetratelabs/wazero/api"
	"github.com/tetratelabs/wazero/imports/wasi_snapshot_preview1"
	"github.com/tetratelabs/wazero/sys"
)

func main() {
	switch {
	case len(os.Args) >= 4 && os.Args[1] == "wasm":
		if err := runWasm(os.Args[2], os.Args[3], os.Args[4:]); err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
	case len(os.Args) == 2 && os.Args[1] == "host":
		runHost()
	default:
		fmt.Fprintln(os.Stderr, "usage: sigbench-go wasm <module.wasm> <dir> [args...] | sigbench-go host")
		os.Exit(2)
	}
}

// runWasm instantiates module with WASI plus failing `muxl` host imports
// (sigbench signs with in-sandbox PEM keys, never the host callbacks).
func runWasm(module, dir string, args []string) error {
	ctx := context.Background()
	bin, err := os.ReadFile(module)
	if err != nil {
		return err
	}
	r := wazero.NewRuntime(ctx)
	defer r.Close(ctx)
	wasi_snapshot_preview1.MustInstantiate(ctx, r)
	if _, err := r.NewHostModuleBuilder("muxl").
		NewFunctionBuilder().
		WithFunc(func(context.Context, api.Module, uint32, uint32, uint32, uint32) uint32 { return ^uint32(0) }).
		Export("host_sign").
		NewFunctionBuilder().
		WithFunc(func(context.Context, api.Module, uint32, uint32, uint32) uint32 { return ^uint32(0) }).
		Export("host_get_manifest").
		Instantiate(ctx); err != nil {
		return err
	}
	cfg := wazero.NewModuleConfig().
		WithStdout(os.Stdout).WithStderr(os.Stderr).
		WithArgs(append([]string{"sigbench"}, args...)...).
		WithEnv("SIGBENCH_MS", os.Getenv("SIGBENCH_MS")).
		WithSysWalltime().WithSysNanotime().WithRandSource(rand.Reader).
		WithFSConfig(wazero.NewFSConfig().WithReadOnlyDirMount(dir, "/fx"))
	_, err = r.InstantiateWithConfig(ctx, bin, cfg)
	if exit := (*sys.ExitError)(nil); errors.As(err, &exit) && exit.ExitCode() == 0 {
		return nil
	}
	return err
}
