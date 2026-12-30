# teravoice

Push-to-talk voice input for macOS, in Rust. Hold ⌘⌫, speak, and the text appears at the cursor. Work in progress.

- Recognition runs on the Mac with [Kanaria v1.0](https://huggingface.co/Parakeet-Inc/kanaria) (Japanese), through
  [speech.cpp](https://github.com/nyosegawa/speech.cpp). The model (282 MB) is downloaded at the first launch.
- The model is loaded while in use and leaves memory after 5 minutes.
- While teravoice runs, ⌘⌫ does nothing else in any app. The shortcut can be changed in `~/.config/teravoice/config.toml`.
- Needs macOS 26 or later on Apple silicon, and access to the microphone and Accessibility.

The plan and the design are in [PLAN.md](PLAN.md) (Japanese).

Licensed under MIT or Apache-2.0. Third-party software: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
