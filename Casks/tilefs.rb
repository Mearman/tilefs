# Rendered by scripts/render_manifests.py from the release's SHA256SUMS. Do not edit by hand.
cask "tilefs" do
  version "0.1.1"
  sha256 "bf9ae9e1e3af2a65901e789e479976a9ad466a2f34d12e67c77342eb9dd01f31"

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
