{ lib, stdenv, writeText, pinentry_mac, pinentry-qt, vulnix, switcher, withPinentry ? true, withVulnix ? true }:
let
  pinentry = if stdenv.hostPlatform.isDarwin then pinentry_mac else pinentry-qt;
  vulnixRuntimeOnly = vulnix.overrideAttrs (old: {
    doInstallCheck = false;
    patches = (old.patches or [ ]) ++ [ ./vulnix-nvd-retry.patch ./vulnix-batch-derivers.patch ];
    postPatch = (old.postPatch or "") + ''
      substituteInPlace src/vulnix/derivation.py --replace-fail \
        'patches or envVars.get("patches", "")' \
        'patches or envVars.get("patches") or " ".join(map(str, json.loads(envVars.get("__json", "{}")).get("patches") or []))'
    '';
    postFixup = (old.postFixup or "") + ''
      rm $out/nix-support/propagated-build-inputs
    '';
  });
in
writeText "wsctl-defaults" ''
  WORKSTATION_TOOLS=${lib.makeBinPath ([ switcher ] ++ lib.optional withVulnix vulnixRuntimeOnly)}
  ${lib.optionalString withPinentry "WORKSTATION_PINENTRY_DEFAULT=${lib.getExe pinentry}"}
''
