# Building Beta 3

Extract the source ZIP. Use a Windows x64 Rust stable toolchain supporting edition 2024 with its linker. The release was tested on x86_64-pc-windows-gnu. Cargo needs the locked crates cached for offline builds.

    cargo build --release --locked
    cargo test --release --locked

Install a matching edition and copy its contents into a new folder for the licensed models and matching MediaPipe C ABI. Keep Data and its subfolders intact. Copy target/release/jarvis-desktop.exe as JARVIS Beta.exe, system-check.exe as System Check.exe and face-encoder.exe as Data/face-encoder.exe. Replace the three executable hashes in Data/checksums.txt with the rebuilt SHA-256 values before running System Check.exe --batch. The diagnostic uses synthetic audio and blank frames. Start JARVIS Beta.exe --preview for graphics only.

The seven ignored tests are opt-in. Set NATIVE_DATA to the extracted Data folder, TEST_FACE to a single front-facing sample portrait and FIXTURES to the directory of hand images and recorded landmark sequences named in src/landmarks.rs and src/hands.rs. These third-party fixtures are separate. The two live tests briefly open the default microphone and camera. Exit any running instance first.

    cargo test --release --locked -- --ignored --skip published_release_update --test-threads=1

The application code is Rust with GLSL shaders. Speech uses Windows SAPI and WinMM. Media Foundation supplies camera frames. Native MediaPipe supplies landmarks. The Rust face encoder hosts Windows ML in a separate process during verification. Keep the matching DLL and model versions.

Compile Setup.nsi with NSIS 3 and pass EDITION, VERSION, PAYLOAD and OUTPUT
as preprocessor definitions. PAYLOAD is the complete installed edition folder.
Set Data/update-repo.txt to your public GitHub owner/repository. Release tags
must use vMAJOR.MINOR.PATCH-beta.NUMBER. Upload each installer and list its
SHA-256 in SHA256SUMS.txt using two spaces between the hash and filename.

To test the published update channel, set JARVIS_TEST_REPO to cold-user/JARVIS-Desktop and run cargo test --release --locked published_release_update -- --ignored. This downloads and verifies all three installers without launching them.
