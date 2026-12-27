#!/usr/bin/env python3
"""Verify an OCI archive and report manifest/config/layout digests."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import tarfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("--revision", required=True)
    parser.add_argument("--dtf-revision", required=True)
    parser.add_argument("--platform", default="linux/amd64")
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    with tarfile.open(args.archive, "r:*") as archive:
        files = {entry.name.removeprefix("./"): entry for entry in archive.getmembers() if entry.isfile()}

        def read(name):
            with archive.extractfile(files[name]) as stream:
                return stream.read()

        def blob(descriptor):
            digest = descriptor["digest"]
            assert re.fullmatch(r"sha256:[0-9a-f]{64}", digest)
            name = "blobs/sha256/" + digest[7:]
            entry = files[name]
            assert entry.size == descriptor["size"]
            with archive.extractfile(entry) as stream:
                assert hashlib.file_digest(stream, "sha256").hexdigest() == digest[7:]
            return json.loads(read(name)) if name.endswith(".json") or descriptor["mediaType"].endswith("+json") else None

        assert json.loads(read("oci-layout"))["imageLayoutVersion"] == "1.0.0"
        top = read("index.json")
        candidates = []

        def walk(index):
            assert index["schemaVersion"] == 2
            for descriptor in index["manifests"]:
                if descriptor["mediaType"] == "application/vnd.oci.image.index.v1+json":
                    walk(blob(descriptor))
                    continue
                if descriptor["mediaType"] != "application/vnd.oci.image.manifest.v1+json":
                    continue
                platform = descriptor.get("platform", {})
                if platform and (platform.get("os"), platform.get("architecture")) != tuple(args.platform.split("/", 1)):
                    continue
                manifest = blob(descriptor)
                config = blob(manifest["config"])
                if (config.get("os"), config.get("architecture")) == tuple(args.platform.split("/", 1)):
                    candidates.append((descriptor, manifest, config))

        walk(json.loads(top))
        assert len(candidates) == 1, f"expected exactly one {args.platform} image"
        descriptor, manifest, config = candidates[0]
        labels = config.get("config", {}).get("Labels", {})
        assert labels.get("org.opencontainers.image.revision") == args.revision
        assert labels.get("io.digitfactory.libraries.revision") == args.dtf_revision
        for layer in manifest["layers"]:
            blob(layer)
        receipt = {
            "scope": "OCI archive integrity and declared provenance; not registry or runtime evidence",
            "platform": args.platform,
            "manifestDigest": descriptor["digest"],
            "configDigest": manifest["config"]["digest"],
            "layoutIndexDigest": "sha256:" + hashlib.sha256(top).hexdigest(),
            "chatRustRevision": args.revision,
            "dtfRevision": args.dtf_revision,
            "layersVerified": len(manifest["layers"]),
        }
    args.out.write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(receipt, indent=2))


if __name__ == "__main__":
    main()
