# Local compatibility patch (lopdf 0.38.0)
Source: the upstream lopdf 0.38.0 crates.io package, MIT license (LICENSE). Only
library sources, manifest and licensing/readme are redistributed; examples,
tests and assets from the upstream package are not needed by ShunyaPDF.

Compatibility changes to src/encryption/algorithms.rs:
* Permit redundant Length=40 for version 1, whose required key size is 40 bits.
* When the ID array is absent in a V=1/R=2 document, use zero ID bytes in the
  documented key derivation. Malformed ID arrays are still errors.

In src/document.rs, resolve a direct trailer Encrypt dictionary as well as an indirect reference; only remove an encryption object when one actually exists.

All changes leave normal password authentication in place. ShunyaPDF does not
accept an encrypted document unless the underlying library successfully
authenticates using its empty-password reader and sets encryption_state.
These are interoperability fixes for legacy encrypted PDFs, not password bypasses.
