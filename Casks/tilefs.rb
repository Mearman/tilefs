# Rendered by scripts/render_manifests.py from the release's SHA256SUMS. Do not edit by hand.
cask "tilefs" do
  version "0.1.0"
  sha256 "cbd01fd693b8c87a1c61190f51b7c3c8922356ac8947b052b9b9d70d3ee0f77c"

  url "https://github.com/Mearman/tilefs/releases/download/v#{version}/tilefs-#{version}-macos-universal.tar.gz"
  name "tilefs"
  desc "Disk usage that adds up: scan, rank and reconcile a directory tree against its volume"
  homepage "https://github.com/Mearman/tilefs"

  binary "tilefs"

  # The binary is ad-hoc signed, not notarised: clear the download quarantine so it runs.
  postflight do
    system_command "/usr/bin/xattr",
                   args: ["-dr", "com.apple.quarantine", "#{staged_path}/tilefs"],
                   must_succeed: false
  end
end
