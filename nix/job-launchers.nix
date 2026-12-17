{ lib, runCommandCC, writeText }:

{ directory, jobs }:

let
  inAppBundle = job: lib.hasInfix ".app/Contents/MacOS/" (lib.head job.command);
  names = lib.attrNames (lib.filterAttrs (_: job: !inAppBundle job) jobs);
  launchers = runCommandCC "job-launchers" { } ''
    mkdir -p $out
    ${lib.concatMapStringsSep "\n" (name: "$CC -Wall -Werror -o $out/${lib.escapeShellArg name} ${./job-launcher.c}") names}
  '';
in
{
  plists = lib.mapAttrs (name: job:
    writeText "${job.config.Label}.plist" (lib.generators.toPlist { escape = true; } (
      removeAttrs job.config [ "Program" ] // {
        ProgramArguments = lib.optional (!inAppBundle job) "${directory}/${name}" ++ job.command;
      }
    ))) jobs;

  install = ''
    launchers=${lib.escapeShellArg directory}
    mkdir -p "$launchers"
    for source in ${launchers}/*; do
      [ -e "$source" ] || continue
      target="$launchers/''${source##*/}"
      if ! /usr/bin/cmp -s "$source" "$target"; then
        /usr/bin/install -m 755 "$source" "$target.new"
        mv -f "$target.new" "$target"
      fi
    done
    for target in "$launchers"/*; do
      [ -e "${launchers}/''${target##*/}" ] || rm -f "$target"
    done
  '';
}
