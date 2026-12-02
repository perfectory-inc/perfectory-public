// Fixture for tools/semgrep/rules/photo-urls-through-the-builder.yml (`opengrep scan --test`). Not compiled.

function byHand(base: string, sha: string): string[] {
  return [
    // ruleid: photo-urls-through-the-builder
    `${base}/media/display/sha256/${sha}.jpg`,
    // ruleid: photo-urls-through-the-builder
    `${base}/cdn-cgi/image/width=400,fit=scale-down,format=webp/media/${sha}.jpg`,
  ];
}

function throughTheBuilder(store: MediaStore, photo: StoredFile): (string | null)[] {
  return [
    // ok: photo-urls-through-the-builder
    mediaFileSrc(store, photo),
    // ok: photo-urls-through-the-builder
    photoSrcSet(store, photo, "webp"),
  ];
}
