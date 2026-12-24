# The start screen's font: Unifont whole is 5 MB, and it goes in the boot image. Keep Latin letters,
# the dashes and quotes a message may hold, and the block the script cuts its bars from.
{ pkgs }:
let
  shown = "U+0020-007E,U+00A0-00FF,U+2010-2026,U+2588";
in
# The boot image must not carry Python: the font may refer to nothing in the store.
pkgs.runCommand "wros-start-font" {
  nativeBuildInputs = [ pkgs.python3Packages.fonttools ];
  allowedReferences = [ ];
} ''
  mkdir -p "$out"
  pyftsubset ${pkgs.unifont.out}/share/fonts/opentype/unifont/unifont.otf --unicodes=${shown} --output-file="$out/unifont-start.otf"
''
