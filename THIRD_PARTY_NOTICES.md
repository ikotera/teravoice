# Third-party notices

teravoice.app contains the following software.

## speech.cpp (`Contents/MacOS/speech`, unmodified release binary)

https://github.com/nyosegawa/speech.cpp — MIT License. It contains ggml, cpp-httplib and miniaudio.

- speech.cpp: Copyright (c) 2026 Sakasegawa
- ggml: Copyright (c) 2023-2026 The ggml authors
- cpp-httplib: Copyright (c) 2017 yhirose
- miniaudio: public domain (Unlicense) or MIT No Attribution

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## Rust crates

The `teravoice` executable is built from the crates listed in `Cargo.lock`, among them cpal (Apache-2.0),
objc2, block2 and dispatch2 (MIT, or Zlib/Apache-2.0/MIT), rustls (Apache-2.0, ISC or MIT), aws-lc-rs and aws-lc-sys
(ISC, Apache-2.0 and OpenSSL-derived code), webpki-roots (CDLA-Permissive-2.0), tungstenite, ureq and
security-framework (MIT OR Apache-2.0), serde, serde_json, toml and base64 (MIT OR Apache-2.0).

## Downloaded separately, not part of the app

- Kanaria v1.0 by Parakeet Inc., Apache License 2.0 (https://huggingface.co/Parakeet-Inc/kanaria), in the GGUF
  conversion of https://huggingface.co/sakasegawa/kanaria-GGUF. The ModernBERT-Ja-70M part is under the MIT License.
