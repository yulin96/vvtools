cask "vvtools" do
  arch arm: "arm64", intel: "x64"

  version "0.1.3"
  sha256 arm: "1ac86fe1b92fc5ea0c70b5e9d2436c2324ca9f9bdcbb55dbcc2a29ce21201276",
         intel: "0e098798426fb7c593f787b3e2a11789f6f7f1c180e6c23174aff8d0eb77e426"

  url "https://github.com/yulin96/vvtools/releases/download/v#{version}/vvtools-#{version}-#{arch}.dmg"
  name "VVTools"
  desc "Cross-platform batch media conversion and compression utility"
  homepage "https://github.com/yulin96/vvtools"

  livecheck do
    url :url
    strategy :github_latest
  end

  app "VVTools.app"

  postflight_steps do
    run "/usr/bin/xattr",
        args: ["-dr", "com.apple.quarantine", "{{appdir}}/VVTools.app"]
  end

  zap trash: "~/Library/Application Support/VVTools"
end
