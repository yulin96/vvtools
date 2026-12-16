cask "vvtools" do
  arch arm: "arm64", intel: "x64"

  version "0.1.2"
  sha256 arm: "66b0f10b7745e9f22446ef1a7c7d438817ea46cbea2ff398d2280d402ec51d0a",
         intel: "4b7b03865dc4cb31c5000a35ff09838828fcf90410596f798526e169bdfc0f43"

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
