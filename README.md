# teravoice

Push-to-talk voice input for macOS, in Rust. Hold ⌘⌫, speak, and the text appears at the cursor. Work in progress.

- Engines on the Mac: [Kanaria v1.0](https://huggingface.co/Parakeet-Inc/kanaria) (Japanese), through
  [speech.cpp](https://github.com/nyosegawa/speech.cpp), and macOS speech recognition. The Kanaria model (282 MB) is
  downloaded at the first launch, loaded while in use, and leaves memory after 5 minutes.
- Engines in the cloud, with your own API key: Gemini and OpenAI. If one fails, macOS recognizes the speech instead.
- Optional: Claude, Gemini or OpenAI can polish the text. The recognized text appears first, then its mistakes are
  corrected in place.
- The settings window is a separate process, so it takes no memory while closed.
- While teravoice runs, ⌘⌫ does nothing else in any app. The shortcut can be changed in the settings.
- Needs macOS 26 or later on Apple silicon, and access to the microphone and Accessibility.

The plan and the design are in [PLAN.md](PLAN.md) (Japanese).

Licensed under MIT or Apache-2.0. Third-party software: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
