#!/usr/bin/env bash
# Sourced by build-apk.sh after its SDK paths, runtime pins and source root are loaded.

# link_apk_resources <manifest> <assets> <out_dir>: compile the shared product icon and link an
# unsigned APK. Uses the caller's build_tools, android_jar, min_sdk, repo_root and pin function.
link_apk_resources() {
    local manifest="$1" assets="$2" output="$3"
    local resources="$output/launcher-res"
    rm -rf "$resources"
    mkdir -p "$resources/mipmap-anydpi-v26" "$resources/drawable-nodpi" "$resources/drawable" "$resources/values" "$resources/values-v31"
    install -m 0644 "$repo_root/assets/branding/title.png" "$assets/startup-title.png"
    install -m 0644 "$repo_root/assets/startup-screen.json" "$assets/startup-screen.json"
    python3 "$repo_root/packaging/android/startup-resources.py" "$repo_root/assets/startup-screen.json" "$resources"
    link_launcher_icon "$resources" "$output/icons"
    "$build_tools/aapt2" compile --dir "$resources" -o "$output/resources.zip"
    "$build_tools/aapt2" link -o "$output/unsigned.apk" -I "$android_jar" \
        --manifest "$manifest" -A "$assets" "$output/resources.zip" \
        -0 .ttf \
        --min-sdk-version "$min_sdk" --target-sdk-version "$(pin target_sdk)"
}

# link_launcher_icon <resources> <icons>: the icon at every density, whole for the startup screen,
# whose `<bitmap>` accepts only an image, and as the foreground of the adaptive launcher icon. Its
# cube stays inside the 66 of 108 dp no mask covers.
link_launcher_icon() {
    local resources="$1" icons="$2" density icon foreground
    while read -r density icon foreground; do
        bash "$repo_root/packaging/icons/render.sh" "$icons" "$icon" "$foreground"
        mkdir -p "$resources/mipmap-$density"
        install -m 0644 "$icons/icon-$icon.png" "$resources/mipmap-$density/startup_icon.png"
        install -m 0644 "$icons/icon-$foreground.png" "$resources/mipmap-$density/ic_launcher_foreground.png"
    done <<'DENSITIES'
mdpi 48 108
hdpi 72 162
xhdpi 96 216
xxhdpi 144 324
xxxhdpi 192 432
DENSITIES
    install -m 0644 "$repo_root/packaging/android/ic_launcher.xml" "$resources/mipmap-anydpi-v26/ic_launcher.xml"
}

# Append mmap-ready dex and native libraries that Android extracts during install.
append_apk_code() (
    local apk="$2"
    cd "$1" || return
    zip -q -0 "$apk" classes.dex && zip -q -r "$apk" lib
)
