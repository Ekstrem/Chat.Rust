#!/usr/bin/env python3
"""Verify BuildKit OCI exports. Optionally pair two native exports without rebuilding layers."""

import argparse
import hashlib
import io
import json
from pathlib import Path
import re
import sys
import tarfile


INDEX = "application/vnd.oci.image.index.v1+json"
MANIFEST = "application/vnd.oci.image.manifest.v1+json"
CONFIG = "application/vnd.oci.image.config.v1+json"
LAYER = "application/vnd.oci.image.layer.v1.tar"
MIRROR_JSON_LIMIT = 8 * 1024**2
SERVICES = ("messages", "agents", "access-control", "board")


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def digest(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


def platform_of(obj):
    return f"{obj.get('os')}/{obj.get('architecture')}"


def unique_fields(pairs):
    obj = dict(pairs)
    require(len(obj) == len(pairs), "duplicate image field")
    return obj


def mirror_descriptor(desc, media_types, limit):
    # The stand copies one executable child, never an attestation or external layer.
    require(desc["mediaType"] in media_types and type(desc["size"]) is int and 0 < desc["size"] <= limit and
            "urls" not in desc and "artifactType" not in desc and
            desc.get("annotations", {}).get("vnd.docker.reference.type") != "attestation-manifest",
            "incompatible mirror descriptor")


def diff_ids(cfg, layer_count):
    layers = cfg["rootfs"]["diff_ids"]
    require(isinstance(layers, list) and len(layers) == layer_count and
            all(re.fullmatch(r"sha256:[0-9a-f]{64}", d) for d in layers), "invalid OCI diff IDs")
    return layers


def check_loaded(path, cfg, layer_count):
    # Skopeo can convert the manifest to Docker format. Compare the ordered
    # uncompressed layers and runtime settings, not the daemon's manifest ID.
    images = json.loads(path.read_bytes())
    require(isinstance(images, list) and len(images) == 1, "expected one daemon image")
    image = images[0]
    layers = diff_ids(cfg, layer_count)
    mismatches, defaults = [], []
    if image.get("Os") != cfg["os"] or image.get("Architecture") != cfg["architecture"]:
        mismatches.append("platform")
    if image["RootFS"].get("Layers") != layers:
        mismatches.append("layers")
    for key in ("Entrypoint", "Cmd", "User", "Env", "WorkingDir", "Labels"):
        before, after = cfg["config"].get(key), image["Config"].get(key)
        if before == after:
            continue
        # Docker serializes omitted OCI defaults as empty strings/arrays.
        if ((key == "WorkingDir" and before in (None, "") and after in (None, "")) or
                (key == "Cmd" and before in (None, []) and after in (None, []))):
            defaults.append(key)
        else:
            mismatches.append(key)
    # Never include environment values or arbitrary image content in annotations.
    if mismatches:
        print("::error title=Loaded image mismatch::" + ", ".join(mismatches), file=sys.stderr)
        raise ValueError("different daemon image: " + ", ".join(mismatches))
    if defaults:
        print("::notice title=Equivalent empty Docker defaults::" + ", ".join(defaults), file=sys.stderr)


class Export:
    def __init__(self, archive):
        self.archive = archive
        self.files = {}
        self.checked = set()
        for entry in archive.getmembers():
            if entry.isdir():
                continue
            name = entry.name.removeprefix("./")
            require(entry.isfile() and name not in self.files, "ambiguous OCI archive member")
            self.files[name] = entry
        require(json.loads(self.read("oci-layout"))["imageLayoutVersion"] == "1.0.0", "layout version")
        self.top = self.read("index.json")

    def read(self, name):
        with self.archive.extractfile(self.files[name]) as stream:
            return stream.read()

    def blob(self, descriptor, *, parse=True, mirror_type=None):
        if mirror_type:
            mirror_descriptor(descriptor, (mirror_type,), MIRROR_JSON_LIMIT)
        sha = descriptor["digest"]
        require(re.fullmatch(r"sha256:[0-9a-f]{64}", sha) and not descriptor.get("urls"), "invalid blob reference")
        name = "blobs/sha256/" + sha[7:]
        entry = self.files[name]
        require(entry.size == descriptor["size"], "blob size mismatch")
        if name not in self.checked:
            with self.archive.extractfile(entry) as stream:
                require(hashlib.file_digest(stream, "sha256").hexdigest() == sha[7:], "blob digest mismatch")
            self.checked.add(name)
        if parse:
            return json.loads(self.read(name), object_pairs_hook=unique_fields if mirror_type else None)

    def manifests(self, index, depth=0):
        require(depth <= 4 and index["schemaVersion"] == 2, "unsupported index")
        for descriptor in index["manifests"]:
            if descriptor["mediaType"] == INDEX:
                yield from self.manifests(self.blob(descriptor), depth + 1)
            else:
                require(descriptor["mediaType"] == MANIFEST, "unexpected OCI descriptor")
                yield descriptor

    def verify(self, platform, args, *, native=False):
        entries = list(self.manifests(json.loads(self.top)))
        mirror = args.service == "agents"
        matches = []
        for desc in entries:
            if desc.get("platform") and platform_of(desc["platform"]) != platform:
                continue
            manifest = self.blob(desc, mirror_type=MANIFEST if mirror else None)
            cfg = self.blob(manifest["config"], mirror_type=CONFIG if mirror else None)
            if platform_of(cfg) == platform:
                matches.append((desc, manifest, cfg))
        require(len(matches) == 1, f"expected exactly one {platform} image")
        desc, manifest, cfg = matches[0]
        labels = cfg.get("config", {}).get("Labels", {})
        require(labels.get("org.opencontainers.image.revision") == args.revision, "Chat.Rust revision mismatch")
        require(labels.get("io.digitfactory.libraries.revision") == args.dtf_revision, "DTF revision mismatch")
        if args.service:
            require(labels.get("io.digitfactory.chat.service") == args.service, "service mismatch")
            require(cfg["config"]["Entrypoint"][0].split("/")[-1] == args.service + "-api", "entrypoint mismatch")
        require(manifest["schemaVersion"] == 2 and manifest["layers"], "empty image")
        if mirror:
            require(manifest.get("mediaType") == MANIFEST and not {"artifactType", "subject"}.intersection(manifest)
                    and isinstance(manifest["layers"], list) and cfg["rootfs"].get("type") == "layers",
                    "incompatible mirror image")
            diff_ids(cfg, len(manifest["layers"]))
        for layer in manifest["layers"]:
            if mirror:
                mirror_descriptor(layer, (LAYER, LAYER + "+gzip", LAYER + "+zstd"), 2 * 1024**3)
            self.blob(layer, parse=False)
        if args.inspect:
            check_loaded(args.inspect, cfg, len(manifest["layers"]))
        if native:
            # Only the native image and its own BuildKit provenance may enter the release.
            require(len(entries) == 2 and platform_of(desc["platform"]) == platform, "unexpected native index")
            att, = [other for other in entries if other is not desc]
            annotations = att.get("annotations", {})
            require(platform_of(att["platform"]) == "unknown/unknown" and
                    annotations.get("vnd.docker.reference.type") == "attestation-manifest" and
                    annotations.get("vnd.docker.reference.digest") == desc["digest"], "unbound attestation")
            metadata = self.blob(att)
            if "subject" in metadata:
                require(metadata["subject"]["digest"] == desc["digest"], "wrong OCI subject")
            self.blob(metadata["config"], parse=False)
            require(metadata["layers"], "missing provenance")
            for layer in metadata["layers"]:
                require(layer["mediaType"] == "application/vnd.in-toto+json", "unexpected attestation layer")
                statement = self.blob(layer)
                require(statement.get("predicateType") in ("https://slsa.dev/provenance/v0.2",
                                                           "https://slsa.dev/provenance/v1"), "not build provenance")
                subjects = statement.get("subject")
                require(isinstance(subjects, list) and subjects, "missing attestation subject")
                require(all(s["digest"].get("sha256") == desc["digest"][7:] for s in subjects),
                        "wrong attestation subject")
        return entries, {
            "scope": "OCI archive integrity and declared provenance; not registry or runtime evidence",
            "platform": platform,
            "manifestDigest": desc["digest"],
            "configDigest": manifest["config"]["digest"],
            "layoutIndexDigest": digest(self.top),
            "chatRustRevision": args.revision,
            "dtfRevision": args.dtf_revision,
            "layersVerified": len(manifest["layers"]),
        }


def encode(value):
    return json.dumps(value, separators=(",", ":"), sort_keys=True).encode()


def pair(amd, arm, args):
    manifests, receipts = [], []
    for source, arch in ((amd, "linux/amd64"), (arm, "linux/arm64")):
        entries, receipt = source.verify(arch, args, native=True)
        manifests.extend(entries)
        receipts.append(receipt)
    index = encode({"schemaVersion": 2, "mediaType": INDEX, "manifests": manifests})
    if args.service == "agents":
        require(len(index) <= MIRROR_JSON_LIMIT, "mirror index too large")
    ref = {"mediaType": INDEX, "digest": digest(index), "size": len(index)}
    # Recreate only the index and tar headers, never extract input paths or re-encode layers.
    with tarfile.open(args.release, "x", format=tarfile.USTAR_FORMAT) as out:
        def add(name, data):
            entry = tarfile.TarInfo(name)
            entry.size = len(data)
            out.addfile(entry, io.BytesIO(data))

        add("oci-layout", encode({"imageLayoutVersion": "1.0.0"}))
        add("index.json", encode({"schemaVersion": 2, "mediaType": INDEX, "manifests": [ref]}))
        # Rootless OCI readers must not need to create implicit root-owned parents.
        for directory in ("blobs", "blobs/sha256"):
            entry = tarfile.TarInfo(directory)
            entry.type = tarfile.DIRTYPE
            entry.mode = 0o755
            out.addfile(entry)
        add("blobs/sha256/" + ref["digest"][7:], index)
        for name in sorted(amd.checked | arm.checked):
            src = amd if name in amd.checked else arm
            entry = tarfile.TarInfo(name)
            entry.size = src.files[name].size
            with src.archive.extractfile(src.files[name]) as stream:
                out.addfile(entry, stream)
    return {"service": args.service, "indexDigest": ref["digest"], "images": receipts}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("--revision", required=True)
    parser.add_argument("--dtf-revision", required=True)
    parser.add_argument("--platform", default="linux/amd64")
    parser.add_argument("--service", choices=SERVICES)
    parser.add_argument("--inspect", type=Path, help="compare one docker image inspect result to the verified config")
    parser.add_argument("--arm64", type=Path, help="second native export to pair with the amd64 archive")
    parser.add_argument("--release", type=Path, help="new OCI archive containing both verified native exports")
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    if args.inspect and (not args.service or args.arm64 or args.release):
        parser.error("--inspect requires one service and one platform")
    if args.arm64 or args.release:
        if not (args.arm64 and args.release and args.service and args.platform == "linux/amd64"):
            parser.error("pairing requires an amd64 archive, --arm64, --release and --service")
    paths = [p for p in (args.archive, args.arm64, args.release, args.inspect) if p is not None]
    if any(args.out.resolve() == p.resolve() or (args.out.exists() and p.exists() and args.out.samefile(p))
           for p in paths):
        parser.error("receipt must not overwrite an input or archive")
    with tarfile.open(args.archive, "r:*") as archive:
        source = Export(archive)
        if args.arm64:
            with tarfile.open(args.arm64, "r:*") as arm:
                receipt = pair(source, Export(arm), args)
        else:
            _, receipt = source.verify(args.platform, args)
    args.out.write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(receipt, indent=2))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, TypeError, IndexError, AttributeError, OSError, tarfile.TarError) as error:
        raise SystemExit(f"OCI verification failed: {error}") from None
