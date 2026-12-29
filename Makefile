# Ruya (Rust). Builds Windows binaries from WSL with cargo-xwin and runs them through WSL interop.
SHELL := /bin/bash
export CARGO_TARGET_DIR ?= $(HOME)/.cache/rsruya-target
export XWIN_ACCEPT_LICENSE := 1
ARCH ?= x64
TARGET := $(if $(filter arm64,$(ARCH)),aarch64-pc-windows-msvc,x86_64-pc-windows-msvc)
LINUX := x86_64-unknown-linux-gnu
ENV := . $(HOME)/.cargo/env &&
CARGO := $(ENV) cargo xwin
BIN := $(CARGO_TARGET_DIR)/$(TARGET)/debug
# Crates that build and test on Linux (no Windows, no UI toolkit).
PORTABLE := -p ruya-core -p ruya-session
WINDOWS := -p ruya-win -p ruya-session -p ruya-app -p ruya-cli
GPUI_D3D11 := gpui_renderer_d3d11-0.3.0
SHADERS := shaders/$(GPUI_D3D11)
CSHARP ?= ../guckloch
FIXTURES := crates/ruya-core/tests/fixtures/settings
VERIFY := $(CARGO_TARGET_DIR)/settings-verify

.PHONY: help build release dist run share test test-linux test-win test-desktop test-input check clippy fmt ui-renders shaders fixtures fixtures-verify parity site site-serve site-deploy clean

help:
	@echo "make build [ARCH=arm64]        debug build of the crates (Windows)"
	@echo "make release [ARCH=arm64]      release build"
	@echo "make dist                      release zips for x64 and ARM64 (dist/Ruya-VERSION-win-ARCH.zip)"
	@echo "make run [ARGS=--demo]         build and start Ruya"
	@echo "make test                      Linux tests (core, session) + Windows tests (no input)"
	@echo "make test-desktop              tests that open windows on the desktop (serial, no input)"
	@echo "make test-input                tests that inject keys/clicks or take the foreground:"
	@echo "                               run them yourself, never while you are typing"
	@echo "make check                     fmt check + clippy + test + the app's self-test"
	@echo "make ui-renders                a PNG of every surface in light and dark (dist/ui/; no input)"
	@echo "make shaders                   recompile GPUI's D3D11 shaders (after a GPUI upgrade)"
	@echo "make fixtures                  regenerate settings.json fixtures with the C# app ($(CSHARP))"
	@echo "make fixtures-verify           check that C# reads the settings Rust writes back unchanged"
	@echo "make parity                    every ported C# test has a Rust test of the same name"
	@echo "make share REGION=X,Y,W,H      share a screen region headless (ruya-cli); type live/freeze/cover/quit"
	@echo "make site                      stage the website: copy docs/images into site/img"
	@echo "make site-serve [PORT=8080]    stage and preview the website on http://localhost:PORT"
	@echo "make site-deploy               stage and publish the website to ruya.aayo.dev (cf CLI)"

build:
	$(CARGO) build --target $(TARGET)

release:
	$(CARGO) build --release --target $(TARGET)

# One zip per architecture holding Ruya.exe (GPUI's shaders, the icon and the version resource are
# inside it) and the README.
VERSION := $(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
dist:
	mkdir -p dist
	@for arch in x64 arm64; do \
		target=$$([ $$arch = arm64 ] && echo aarch64-pc-windows-msvc || echo x86_64-pc-windows-msvc); \
		$(CARGO) build --release -p ruya-app --target $$target || exit 1; \
		zip -j -X -q -o dist/Ruya-$(VERSION)-win-$$arch.zip.new $(CARGO_TARGET_DIR)/$$target/release/Ruya.exe README.md LICENSE NOTICE || exit 1; \
		mv -f dist/Ruya-$(VERSION)-win-$$arch.zip.new dist/Ruya-$(VERSION)-win-$$arch.zip; \
		echo "dist/Ruya-$(VERSION)-win-$$arch.zip"; \
	done

run: build
	$(BIN)/Ruya.exe $(ARGS)

REGION ?= 100,100,1280,720
share: build
	$(BIN)/ruya-cli.exe --share-region $(REGION) $(ARGS)

test: test-linux test-win

test-linux:
	$(ENV) cargo test $(PORTABLE) --target $(LINUX)

# Every crate's tests that need no desktop (WARP rendering, fakes), on Windows.
test-win:
	tools/wintest.sh $(WINDOWS) -p ruya-core

test-desktop:
	tools/wintest.sh $(WINDOWS) -- --ignored --test-threads=1 --skip interactive::

# Real keyboard/mouse input and foreground changes: run it yourself, hands off the keyboard.
test-input: build
	tools/wintest.sh $(WINDOWS) -- --ignored --test-threads=1 interactive::
	$(BIN)/Ruya.exe --self-test --input

check:
	$(ENV) cargo fmt $(PORTABLE) $(WINDOWS) --check
	$(CARGO) clippy $(PORTABLE) $(WINDOWS) --all-targets -- -D warnings
	$(MAKE) test
	$(CARGO) build -p ruya-app
	$(BIN)/Ruya.exe --self-test

# Every surface in light and dark, as PNGs (C#: make ui-renders). Takes no input and no foreground;
# list-*.png shows the titles of the open windows.
ui-renders: build
	mkdir -p dist/ui
	$(BIN)/Ruya.exe --render-ui "$$(wslpath -w dist/ui)"

clippy:
	$(CARGO) clippy $(PORTABLE) $(WINDOWS) --all-targets -- -D warnings

fmt:
	$(ENV) cargo fmt $(PORTABLE) $(WINDOWS)

shaders:
	mkdir -p $(SHADERS)
	cp $$(ls -d $(HOME)/.cargo/registry/src/*/$(GPUI_D3D11))/src/shaders.hlsl $(SHADERS)/
	$(CARGO) build -p gpui-shaders
	$(BIN)/gpui-shaders.exe "$$(wslpath -w $(SHADERS)/shaders.hlsl)" "$$(wslpath -w $(SHADERS))"

fixtures:
	mkdir -p $(FIXTURES)
	dotnet.exe run --project "$$(wslpath -w tools/settings-fixtures/settings-fixtures.csproj)" \
		-p:RuyaCSharp="$$(wslpath -w $(CSHARP))" -- "$$(wslpath -w $(FIXTURES))"

# Every C# Core test has a Rust test of the same name.
# Windows test classes ported so far (milestone by milestone).
WIN_PORTED := CompositorTests RenderLoopTests PreviewTapTargetTests OffscreenCaptureTests OutputWindowTests WgcFrameSourceTests \
  GlobalHotkeysTests LowLevelHooksTests WindowTrackerTests ForegroundWatcherTests WindowEnumeratorTests CaptureExclusionTests \
  --later PreviewTapTargetTests.TiledLoop_FeedsThePreview

APP_PORTED := SessionTests SessionOverlayTests SessionStarterTests SceneResolverTests FollowMeControllerTests PreviewSessionTests FrameFollowsWindowTests \
  --later SessionTests.Session_VideoPlaceholder_WithWindowTracking_StillDetectsClose \
  --later SessionStarterTests.TryTile_Two_StartsTiled --later SessionStarterTests.TryTile_NoneAliveWhileTiled_GoesCovered \
  --later SessionStarterTests.TrySwitchTo_FromTiled_RemembersEachCrop --later SessionStarterTests.TryTile_RestoresRememberedCrops \
  --later FollowMeControllerTests.Controller_Connected_HookClickThenWatcherActivation_SwitchesToTheTickedWindow \
  --later FrameFollowsWindowTests.WindowShare_AnotherAppInFront_CoversTheFrame_AndBringingTheAppBackShowsIt \
  --later FrameFollowsWindowTests.AlwaysOnTopApp_ItsFrameIsTopmostToo_AndAnotherAlwaysOnTopAppInFrontCoversIt \
  --later FrameFollowsWindowTests.RegionShare_FrameStaysOnTop \
  --later FrameFollowsWindowTests.SwitchingTheSharedWindow_MovesTheOverlaysToTheNewWindow_AndARegionPutsThemBackOnTop

parity:
	tools/test-parity.py $(CSHARP)/tests/Ruya.Core.Tests crates/ruya-core
	tools/test-parity.py $(CSHARP)/tests/Ruya.Windows.Tests crates/ruya-win $(WIN_PORTED)
	tools/test-parity.py $(CSHARP)/tests/Ruya.App.Tests crates/ruya-session $(APP_PORTED)

# Rust loads and saves every input fixture; the C# app must read each result back unchanged.
fixtures-verify:
	mkdir -p $(VERIFY)
	$(ENV) cargo run -q -p ruya-core --example settings-roundtrip --target $(LINUX) -- $(FIXTURES) $(VERIFY)
	dotnet.exe run --project "$$(wslpath -w tools/settings-fixtures/settings-fixtures.csproj)" \
		-p:RuyaCSharp="$$(wslpath -w $(CSHARP))" -- verify "$$(wslpath -w $(VERIFY))"

# The website (site/, Worker "ruya" on ruya.aayo.dev). docs/images stays the single source of
# the pictures: they are copied into site/img, which is not committed.
PORT ?= 8080
site:
	rm -rf site/img
	cp -r docs/images site/img

site-serve: site
	python3 -m http.server $(PORT) --directory site

site-deploy: site
	cf deploy site

clean:
	$(ENV) cargo clean
