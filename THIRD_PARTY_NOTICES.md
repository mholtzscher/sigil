# Third-party notices

This file records third-party code, data and assets retained in the Blood-only tree. The Linux staging script embeds this file together with native/host/NOTICE, native/assets/meeting/LICENSE and native/assets/lucide/LICENSE in the binary (native/scripts/stage-linux.sh, embed_notices). Entries for generation-time tools state that provenance explicitly; those tools are not linked into the app.

The updater and release scripts are adapted from [Hex](https://github.com/anomalyco/hex) under the MIT License.

MIT License

Copyright (c) 2026 Christopher Langton

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## Switchblade (matcher and host references)

Text scoring in native/core/matcher.blood is adapted from Switchblade's MIT-licensed matcher at https://github.com/anomalyco/switchblade/blob/63addd12b6861b5e75c6711b297fe5cae9e29952/src/search/matcher.blood (commit 63addd12b6861b5e75c6711b297fe5cae9e29952). Only that matching logic is adapted; no catalog, ranking system or UI is imported. Earlier host references are pinned separately in native/host/NOTICE at commit 36280fba90a0e23009048263190ec0789e5eca35: paste sequence adapted in native/host/mac/clipboard.m, pasteboard filters referenced in native/host/mac/capture.m, and status item referenced in native/host/mac/desktop.m. The MIT text in that file and the text below are identical.

MIT License

Copyright (c) 2026 Anomaly

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## Blood 0.0.28

Stock Blood toolchain 0.0.28 (native/workspace.blood). native/package.lock pins the following packages from https://github.com/anomalyco/blood.git, every entry at commit c3b7430d145ebedb7248e0b92a86780d14c8c211 (the v0.0.28 tag commit): abi, color, gpu, html, http, image, motion, schedule, semver, syntax, tls, tls.awslc, tls.io, toml, ui (blake3 7cda25d0f2e611193ac7998adc1b53ac2fc0fe71621ee56f2705c575b18e3605), ui.app, ui.authority, ui.desktop, ui.doc, ui.handoff, ui.render_plan and ui.tokens. The error-scope, checked-encoder and async-wait patterns in pkg/ui/linux/wgpu_linux.c (Blood 0.0.26 package, as recorded in native/host/linux/celebration.c) are adapted in that file. Blood is licensed under the MIT License, Copyright (c) 2026 Anomaly; the text is reproduced in the Switchblade entry above and shared with it and with rune-wgsl below; it also covers the http and tls.awslc entries in the lockfile list above.

## AWS-LC (via Blood tls.awslc)

HTTPS uses Blood's tls.awslc backend (pkg/tls/awslc in Blood v0.0.28, wired in native/shell/main.blood as tls.awslc.Sys and tls.awslc.Live). It statically links symbol-prefixed prebuilt archives from anomalyco/awslc release v5.19.0-1 (libanomaly_awslc_ssl and libanomaly_awslc_crypto; no system OpenSSL): the linux-x64 archive has sha256 eca8d3abe9fdde789e2a13c6585b7289cbd0a63378c9756216a3efc41cf80597 and the macos-arm64 archive has sha256 b9ff7f1cbf1bcceb60e4c78c48d214957379593a1989ffe4d21de87d210dc942. The full per-target list is in pkg/tls/awslc/package.blood upstream. Upstream is aws/aws-lc tag v5.19.0, commit 99ba05918ab9a80159d7404f8aefc2c21fb668ed: new AWS-LC files are licensed Apache-2.0 OR ISC (Copyright Amazon.com, Inc. or its affiliates), and content inherited from BoringSSL and OpenSSL retains its original licensing, as described in the upstream LICENSE. The pinned Mozilla roots below are supplied to this backend through std.sys.TlsRoots.

The aws/aws-lc tag v5.19.0 ref was independently checked against the GitHub refs API on 2026-12-30: v5.19.0 points directly (type commit) at 99ba05918ab9a80159d7404f8aefc2c21fb668ed, the commit in the paragraph above. The anomalyco/awslc v5.19.0-1 release publishes only the per-target archives and SHA256SUMS.txt, with no separate license file, so the notices below are reproduced verbatim from aws/aws-lc at 99ba05918ab9a80159d7404f8aefc2c21fb668ed: first the upstream NOTICE file, then the notice header of the upstream LICENSE file (new AWS-LC code, inherited BoringSSL and OpenSSL content, mlkem-native / mldsa-native / slhdsa-c, and the third-party libraries compiled into libcrypto/libssl; the upstream file also lists test/build-only components that it states do not trigger license obligations for code linked against AWS-LC), then the full license texts. The generic MIT and BSD 3-Clause bodies in that upstream file are not repeated here: the MIT text appears in the Hex / Switchblade / wgpu-native entries above, and the BSD 3-Clause text appears in the wgpu-native entry below; the Fiat and Jitter Entropy files below are reproduced in full because their texts differ from those generic bodies. The specific copyright notices for the Apache-2.0 OR ISC OR MIT-0 s2n-bignum code, exactly as in third_party/s2n-bignum/s2n-bignum-imported/LICENSE at the same commit, are Copyright Amazon.com, Inc. or its affiliates (ISC) and Copyright 2021-2024 Amazon.com, Inc. or its affiliates (MIT-0); its Apache-2.0 option is covered by the Apache text below and the Amazon copyright in the upstream header.

AWS-LC
Copyright Amazon.com, Inc. or its affiliates. All Rights Reserved.

AWS Libcrypto (AWS-LC)

AWS-LC is a fork of BoringSSL, which is itself a fork of OpenSSL.
Content from these and other sources retains their original licensing,
as described below. New files from AWS-LC are made available under the Apache-2.0 license OR the ISC
license. These licenses are reproduced at the bottom of this file.

```
Copyright Amazon.com, Inc. or its affiliates. All Rights Reserved.
SPDX-License-Identifier: Apache-2.0 OR ISC
```


================================================================================
BoringSSL
================================================================================

BoringSSL is a Google-maintained fork of OpenSSL. Historically, code
authored by Google for BoringSSL was licensed under the ISC License.
BoringSSL has since relicensed upstream to Apache License 2.0. Existing
AWS-LC code originating from BoringSSL retains its ISC license, while
newer code taken from BoringSSL is licensed under Apache License 2.0.

```
Copyright (c) 2014-2024 Google Inc.
SPDX-License-Identifier: ISC
```

Additional individual contributions to BoringSSL-derived code are
covered under the ISC license:

  - Brian Smith (Copyright 2016)
  - Robert Nagy (Copyright 2022)
  - Arm Ltd (Copyright 2020)

```
Copyright (c) 2025-2026 Google Inc.
SPDX-License-Identifier: Apache-2.0
```

================================================================================
OpenSSL
================================================================================

Code derived from the OpenSSL project is licensed under the
Apache License, Version 2.0.

```
Copyright (c) 1998-2011 The OpenSSL Project. All rights reserved.
SPDX-License-Identifier: Apache-2.0
```

Some OpenSSL-derived files also carry the original SSLeay copyright:

```
Copyright (c) 1995-1998 Eric Young (eay@cryptsoft.com). All rights reserved.
SPDX-License-Identifier: Apache-2.0
```

Portions of OpenSSL-derived code include contributions from:

  - Sun Microsystems, Inc. (Copyright 2002)
  - Nokia (Copyright 2005)
  - Intel Corporation (Copyright 2012-2021)

These contributions are covered under the Apache-2.0 license.

================================================================================
mlkem-native
================================================================================

Code from the mlkem-native project is licensed under Apache License 2.0 or MIT or ISC.

```
Copyright (c) The mlkem-native project authors.
SPDX-License-Identifier: Apache-2.0 OR ISC OR MIT
```

================================================================================
mldsa-native
================================================================================

Code from the mldsa-native project is licensed under Apache License 2.0 or MIT or ISC

```
Copyright (c) The mldsa-native project authors.
SPDX-License-Identifier: Apache-2.0 OR ISC OR MIT
```

================================================================================
slhdsa-c
================================================================================

The SLH-DSA implementation in crypto/fipsmodule/slh_dsa is a port of the
slhdsa-c project, which is licensed under Apache License 2.0 or MIT or ISC.

```
Copyright (c) The slhdsa-c project authors.
SPDX-License-Identifier: Apache-2.0 OR ISC OR MIT
```

================================================================================
Third-Party Libraries (compiled into libcrypto/libssl)
================================================================================

Fiat Cryptography
-----------------
Synthesizing Correct-by-Construction Code for Cryptographic Primitives.
See third_party/fiat/LICENSE.

```
Copyright (c) 2015-2020 the fiat-crypto authors.
SPDX-License-Identifier: MIT
```

s2n-bignum
----------
Integer arithmetic routines for cryptography.
See third_party/s2n-bignum/s2n-bignum-imported/LICENSE.

```
Copyright Amazon.com, Inc. or its affiliates. All Rights Reserved.
SPDX-License-Identifier: Apache-2.0 OR ISC OR MIT-0
```

Note: ML-KEM/SHA3 code within s2n-bignum is licensed as
Apache-2.0 OR ISC OR MIT (with attribution), sourced from the
mlkem-native project.

Jitter Entropy RNG
-------------------
CPU Jitter Random Number Generator Library.
See third_party/jitterentropy/jitterentropy-library/LICENSE.

The Jitter Entropy library is dual-licensed under a BSD-style license
and the GNU General Public License Version 2. Amazon expressly elects
to distribute the package under the 3-Clause BSD License and NOT under
GNU General Public License Version 2.

```
Copyright (C) 2017 - 2025, Stephan Mueller <smueller@chronox.de>.
SPDX-License-Identifier: BSD-3-Clause
```

Keccak / AES Reference Implementations
---------------------------------------
Public domain (CC0) contributions.
https://creativecommons.org/public-domain/cc0

Code from sources and by authors listed in comments on top of the respective files.


================================================================================
Third-Party Libraries (NOT compiled into libcrypto/libssl)
================================================================================

The following are used for testing and build tooling only. Distributing
code linked against AWS-LC (libcrypto/libssl) does NOT trigger these
license obligations.

Google Test
-----------
See third_party/googletest/LICENSE.

```
Copyright 2008 Google Inc.
SPDX-License-Identifier: BSD-3-Clause
```

Go Standard Library
-------------------
Code in ssl/test/runner/ is derived from the Go standard library.

```
Copyright (c) The Go Authors. All rights reserved.
SPDX-License-Identifier: BSD-3-Clause
```

Wycheproof Test Vectors
------------------------
Project Wycheproof is a community managed repository of test vectors that can be used by cryptography library
developers to test against known attacks, specification inconsistencies, and other various implementation bugs.

See third_party/wycheproof_testvectors/LICENSE.

```
SPDX-License-Identifier: Apache-2.0
```

Apache License 2.0 (full text, as reproduced in the upstream LICENSE file):

Apache License
Version 2.0, January 2004
http://www.apache.org/licenses/

TERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION

    1. Definitions.

        "License" shall mean the terms and conditions for use, reproduction, and distribution as defined by Sections 1 through 9 of this document.

        "Licensor" shall mean the copyright owner or entity authorized by the copyright owner that is granting the License.

        "Legal Entity" shall mean the union of the acting entity and all other entities that control, are controlled by, or are under common control with that entity. For the purposes of this definition, "control" means (i) the power, direct or indirect, to cause the direction or management of such entity, whether by contract or otherwise, or (ii) ownership of fifty percent (50%) or more of the outstanding shares, or (iii) beneficial ownership of such entity.

        "You" (or "Your") shall mean an individual or Legal Entity exercising permissions granted by this License.

        "Source" form shall mean the preferred form for making modifications, including but not limited to software source code, documentation source, and configuration files.

        "Object" form shall mean any form resulting from mechanical transformation or translation of a Source form, including but not limited to compiled object code, generated documentation, and conversions to other media types.

        "Work" shall mean the work of authorship, whether in Source or Object form, made available under the License, as indicated by a copyright notice that is included in or attached to the work (an example is provided in the Appendix below).

        "Derivative Works" shall mean any work, whether in Source or Object form, that is based on (or derived from) the Work and for which the editorial revisions, annotations, elaborations, or other modifications represent, as a whole, an original work of authorship. For the purposes of this License, Derivative Works shall not include works that remain separable from, or merely link (or bind by name) to the interfaces of, the Work and Derivative Works thereof.

        "Contribution" shall mean any work of authorship, including the original version of the Work and any modifications or additions to that Work or Derivative Works thereof, that is intentionally submitted to Licensor for inclusion in the Work by the copyright owner or by an individual or Legal Entity authorized to submit on behalf of the copyright owner. For the purposes of this definition, "submitted" means any form of electronic, verbal, or written communication sent to the Licensor or its representatives, including but not limited to communication on electronic mailing lists, source code control systems, and issue tracking systems that are managed by, or on behalf of, the Licensor for the purpose of discussing and improving the Work, but excluding communication that is conspicuously marked or otherwise designated in writing by the copyright owner as "Not a Contribution."

        "Contributor" shall mean Licensor and any individual or Legal Entity on behalf of whom a Contribution has been received by Licensor and subsequently incorporated within the Work.
    2. Grant of Copyright License. Subject to the terms and conditions of this License, each Contributor hereby grants to You a perpetual, worldwide, non-exclusive, no-charge, royalty-free, irrevocable copyright license to reproduce, prepare Derivative Works of, publicly display, publicly perform, sublicense, and distribute the Work and such Derivative Works in Source or Object form.
    3. Grant of Patent License. Subject to the terms and conditions of this License, each Contributor hereby grants to You a perpetual, worldwide, non-exclusive, no-charge, royalty-free, irrevocable (except as stated in this section) patent license to make, have made, use, offer to sell, sell, import, and otherwise transfer the Work, where such license applies only to those patent claims licensable by such Contributor that are necessarily infringed by their Contribution(s) alone or by combination of their Contribution(s) with the Work to which such Contribution(s) was submitted. If You institute patent litigation against any entity (including a cross-claim or counterclaim in a lawsuit) alleging that the Work or a Contribution incorporated within the Work constitutes direct or contributory patent infringement, then any patent licenses granted to You under this License for that Work shall terminate as of the date such litigation is filed.
    4. Redistribution. You may reproduce and distribute copies of the Work or Derivative Works thereof in any medium, with or without modifications, and in Source or Object form, provided that You meet the following conditions:
        (a) You must give any other recipients of the Work or Derivative Works a copy of this License; and
        (b) You must cause any modified files to carry prominent notices stating that You changed the files; and
        (c) You must retain, in the Source form of any Derivative Works that You distribute, all copyright, patent, trademark, and attribution notices from the Source form of the Work, excluding those notices that do not pertain to any part of the Derivative Works; and
        (d) If the Work includes a "NOTICE" text file as part of its distribution, then any Derivative Works that You distribute must include a readable copy of the attribution notices contained within such NOTICE file, excluding those notices that do not pertain to any part of the Derivative Works, in at least one of the following places: within a NOTICE text file distributed as part of the Derivative Works; within the Source form or documentation, if provided along with the Derivative Works; or, within a display generated by the Derivative Works, if and wherever such third-party notices normally appear. The contents of the NOTICE file are for informational purposes only and do not modify the License. You may add Your own attribution notices within Derivative Works that You distribute, alongside or as an addendum to the NOTICE text from the Work, provided that such additional attribution notices cannot be construed as modifying the License.

    You may add Your own copyright statement to Your modifications and may provide additional or different license terms and conditions for use, reproduction, or distribution of Your modifications, or for any such Derivative Works as a whole, provided Your use, reproduction, and distribution of the Work otherwise complies with the conditions stated in this License.
    5. Submission of Contributions. Unless You explicitly state otherwise, any Contribution intentionally submitted for inclusion in the Work by You to the Licensor shall be under the terms and conditions of this License, without any additional terms or conditions. Notwithstanding the above, nothing herein shall supersede or modify the terms of any separate license agreement you may have executed with Licensor regarding such Contributions.
    6. Trademarks. This License does not grant permission to use the trade names, trademarks, service marks, or product names of the Licensor, except as required for reasonable and customary use in describing the origin of the Work and reproducing the content of the NOTICE file.
    7. Disclaimer of Warranty. Unless required by applicable law or agreed to in writing, Licensor provides the Work (and each Contributor provides its Contributions) on an "AS IS" BASIS, WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied, including, without limitation, any warranties or conditions of TITLE, NON-INFRINGEMENT, MERCHANTABILITY, or FITNESS FOR A PARTICULAR PURPOSE. You are solely responsible for determining the appropriateness of using or redistributing the Work and assume any risks associated with Your exercise of permissions under this License.
    8. Limitation of Liability. In no event and under no legal theory, whether in tort (including negligence), contract, or otherwise, unless required by applicable law (such as deliberate and grossly negligent acts) or agreed to in writing, shall any Contributor be liable to You for damages, including any direct, indirect, special, incidental, or consequential damages of any character arising as a result of this License or out of the use or inability to use the Work (including but not limited to damages for loss of goodwill, work stoppage, computer failure or malfunction, or any and all other commercial damages or losses), even if such Contributor has been advised of the possibility of such damages.
    9. Accepting Warranty or Additional Liability. While redistributing the Work or Derivative Works thereof, You may choose to offer, and charge a fee for, acceptance of support, warranty, indemnity, or other liability obligations and/or rights consistent with this License. However, in accepting such obligations, You may act only on Your own behalf and on Your sole responsibility, not on behalf of any other Contributor, and only if You agree to indemnify, defend, and hold each Contributor harmless for any liability incurred by, or claims asserted against, such Contributor by reason of your accepting any such warranty or additional liability.

END OF TERMS AND CONDITIONS

APPENDIX: How to apply the Apache License to your work.

To apply the Apache License to your work, attach the following boilerplate notice, with the fields enclosed by brackets "[]" replaced with your own identifying information. (Don't include the brackets!) The text should be enclosed in the appropriate comment syntax for the file format. We also recommend that a file or class name and description of purpose be included on the same "printed page" as the copyright notice for easier identification within third-party archives.

Copyright [yyyy] [name of copyright owner]

Licensed under the Apache License, Version 2.0 (the "License");
you may not use this file except in compliance with the License.
You may obtain a copy of the License at

http://www.apache.org/licenses/LICENSE-2.0

Unless required by applicable law or agreed to in writing, software
distributed under the License is distributed on an "AS IS" BASIS,
WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
See the License for the specific language governing permissions and
limitations under the License.

ISC License (full text, as reproduced in the upstream LICENSE file; pair with the copyright notices above):

Permission to use, copy, modify, and/or distribute this software for
any purpose with or without fee is hereby granted, provided that the
above copyright notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL
WARRANTIES WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED
WARRANTIES OF MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE
AUTHOR BE LIABLE FOR ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL
DAMAGES OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR
PROFITS, WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER
TORTIOUS ACTION, ARISING OUT OF OR IN CONNECTION WITH THE USE OR
PERFORMANCE OF THIS SOFTWARE.

MIT No Attribution (MIT-0) (full text, as reproduced in the upstream LICENSE file; pair with the s2n-bignum copyright above):

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

Fiat Cryptography (third_party/fiat/LICENSE at 99ba05918ab9a80159d7404f8aefc2c21fb668ed, in full):

The MIT License (MIT)

Copyright (c) 2015-2020 the fiat-crypto authors (see
https://github.com/mit-plv/fiat-crypto/blob/master/AUTHORS).

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

Jitter Entropy RNG (third_party/jitterentropy/jitterentropy-library/LICENSE at 99ba05918ab9a80159d7404f8aefc2c21fb668ed, in full; the upstream LICENSE header above records Amazon's election of this BSD form over GPL-2):

Copyright (C) 2017 - 2025, Stephan Mueller <smueller@chronox.de>

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions
are met:
1. Redistributions of source code must retain the above copyright
   notice, and the entire permission notice in its entirety,
   including the disclaimer of warranties.
2. Redistributions in binary form must reproduce the above copyright
   notice, this list of conditions and the following disclaimer in the
   documentation and/or other materials provided with the distribution.
3. The name of the author may not be used to endorse or promote
   products derived from this software without specific prior
   written permission.

ALTERNATIVELY, this product may be distributed under the terms of
the GNU General Public License, in which case the provisions of the GPL2
are required INSTEAD OF the above restrictions.  (This clause is
necessary due to a potential bad interaction between the GPL and
the restrictions contained in a BSD-style copyright.)

THIS SOFTWARE IS PROVIDED ``AS IS'' AND ANY EXPRESS OR IMPLIED
WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES
OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE, ALL OF
WHICH ARE HEREBY DISCLAIMED.  IN NO EVENT SHALL THE AUTHOR BE
LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT
OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR
BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF
LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE
USE OF THIS SOFTWARE, EVEN IF NOT ADVISED OF THE POSSIBILITY OF SUCH
DAMAGE.


## wgpu-native v29.0.1.1 (prebuilt, Linux)

The prebuilt libwgpu_native.a from gfx-rs/wgpu-native release v29.0.1.1 (asset wgpu-linux-x86_64-release.zip, sha256 95a4d90c071005a98d03eab348beaa6b07e16eb00d1dcdb9f8348f75eb97ec5a, as pinned in native/scripts/stage-linux.sh) is statically linked into the Linux build. Upstream at that tag is dual-licensed MIT OR Apache-2.0 (Cargo.toml, LICENSE.MIT and LICENSE.APACHE); it is used here under the MIT License option, whose text follows. The pinned asset was verified on 2026-12-30 by downloading wgpu-linux-x86_64-release.zip from the v29.0.1.1 release: 15962605 bytes, sha256 95a4d90c071005a98d03eab348beaa6b07e16eb00d1dcdb9f8348f75eb97ec5a (matches the pin in the paragraph above and in native/scripts/stage-linux.sh). Its complete entry list is include/webgpu/wgpu.h, include/webgpu/webgpu.h, lib/libwgpu_native.a, lib/libwgpu_native.so, wgpu-native-meta/webgpu.yml and wgpu-native-meta/wgpu-native-git-tag (contents v29.0.1.1): no LICENSE, NOTICE or third-party file is bundled in the asset. That matches the packaging step at the tag itself: the Makefile package target in gfx-rs/wgpu-native at commit 6aed50955d934ac36049ba8d002034841633ae02 (the commit refs/tags/v29.0.1.1 points directly to, type commit) copies only those headers, libraries and wgpu-native-meta files into the zip. include/webgpu/wgpu.h carries no copyright or SPDX marker; include/webgpu/webgpu.h carries the BSD-3-Clause marker reproduced below.

The repository at that commit does maintain authoritative dependency and license-policy lists, though neither is a per-crate notice file: Cargo.lock lists 140 [[package]] entries, and deny.toml (enforced by the repository CI cargo-deny job, cargo deny --all-features check) allows only Apache-2.0, BSD-2-Clause, BSD-3-Clause, CC0-1.0, ISC, MIT, Unicode-3.0, Unlicense and Zlib. Remaining redistribution gap: this entry therefore still does not reproduce per-crate copyright notices for the transitive crates statically linked into libwgpu_native.a (and isolated into the Linux binary by native/scripts/stage-linux.sh). Those notices are not bundled in the asset or the repository root at the pinned tag, and no per-crate license texts are invented here; before redistributing the Linux build they must be generated from the pinned Cargo.lock crates' own upstream LICENSE files. The deny.toml allow-list above is a license policy, not a substitute for those notices.

MIT License

Copyright (c) 2021 The gfx-rs developers

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

The bundled include/webgpu/webgpu.h header in that zip carries Copyright 2019-2023 WebGPU-Native developers and SPDX-License-Identifier: BSD-3-Clause. It comes from the webgpu-native/webgpu-headers submodule pinned at commit 673658bc2bd70ec39fc55ebe6bb0173cf6d0a603 in wgpu-native v29.0.1.1; the upstream BSD 3-Clause License at that commit follows.

BSD 3-Clause License

Copyright (c) 2019, "WebGPU native" developers
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its
   contributors may be used to endorse or promote products derived from
   this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

## libsodium 1.0.20

Pinned static build used by native/host/digest.c (streaming SHA-256 and strict detached Ed25519 verification), prepared by native/scripts/prepare-sodium.sh: libsodium 1.0.20 (1.0.20-RELEASE) from https://github.com/jedisct1/libsodium/releases/download/1.0.20-RELEASE/libsodium-1.0.20.tar.gz, sha256 ebb65ef6ca439333c2bb41a0c1990587288da07f6c7fd07cb3a18cc18d30ce19, built static into the generated native/host/sodium/ tree (its .sigil-sodium-pin marker records source:1.0.20 with that sha256). On Debian hosts with libsodium-dev installed the script may instead copy the distribution static library; the pin above is the canonical source build. libsodium is ISC-licensed; the upstream text follows.

ISC License

Copyright (c) 2013-2024 Frank Denis

Permission to use, copy, modify, and/or distribute this software for any
purpose with or without fee is hereby granted, provided that the above
copyright notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.

## libsecret (Linux)

On Linux, native/host/package.blood links the system Secret Service client library libsecret-1 (libs: secret-1, with GLib and GIO) behind Keychain; the headers are the Debian libsecret-1-dev package (see native/scripts/prepare-build.sh). libsecret is part of GNOME and is licensed under the GNU Lesser General Public License version 2.1 (upstream COPYING). No libsecret version is pinned in this repository: the linked copy is the distribution's libsecret-1, so its exact version is whatever the target Debian release provides. The macOS Keychain binding uses the system Security framework and no third-party library.

## Mozilla CA roots

native/assets/roots.pem is the curl CA bundle (https://curl.se/ca/cacert.pem) extracted from Mozilla's certdata.txt: 113 certificates, with Certificate data from Mozilla as of Thu Dec 3 04:12:02 2026 GMT, conversion by mk-ca-bundle.pl version 1.35, bundle header SHA256 6d177e33ab54b338edfee24dc3868585833636716a320a725137ab4a15927292, and file sha256 e356a5219f234da64b8589947e3a6f1ed9fc0906358c8d354d804bf3c0ff2f12. The bundle header states that the file is subject to the Mozilla Public License 2.0 (https://mozilla.org/MPL/2.0/). The same PEM bytes are mirrored in native/https/roots.blood (ROOTS_PEM) and supplied as pinned trust anchors through std.sys.TlsRoots; missing or unparsable roots fail closed, with no cleartext fallback.

## Go age and agessh

Encrypted messages use the reference Go age implementation in-process, through a pinned Go C archive: native/message/age/main.go imports filippo.io/age, filippo.io/age/agessh, filippo.io/age/armor and golang.org/x/crypto/ssh, and native/scripts/prepare-build.sh builds the archive with CGO_ENABLED=1 go build -buildmode=c-archive (CI pins and checksum-verifies Go 1.27.3 in .github/workflows/ci.yml and release.yml). The resulting archive is linked into the distributed executable, so the executable also contains Go runtime and standard-library code. Module versions are pinned in native/message/age/go.mod (module sigil/message/age):

- filippo.io/age v1.4.0 (age, agessh and armor)
- golang.org/x/crypto v0.55.0
- filippo.io/edwards25519 v1.2.0 (indirect)
- filippo.io/hpke v0.4.0 (indirect)
- golang.org/x/sys v0.47.0 (indirect)

go.sum additionally carries module-graph hashes for c2sp.org/CCTV/age v0.0.0-20260829155415-4448f2097b2d and golang.org/x/term v0.45.0, which are not requires in go.mod.

filippo.io/age is BSD-3-Clause; its text follows. golang.org/x/crypto, x/sys and x/term, together with filippo.io/hpke and filippo.io/edwards25519, ship the Go BSD-3-Clause text (Copyright 2009 The Go Authors; edwards25519 names Google Inc. in its non-endorsement clause and the others name Google LLC), reproduced after the age text. The Go runtime and standard library in the archive are distributed under the same Go BSD-3-Clause text (upstream Go LICENSE, Copyright 2009 The Go Authors). For binary redistribution that license requires the copyright notice, conditions and disclaimer to be reproduced in the documentation or other materials provided with the distribution; this file satisfies that requirement for the distributed executable, since Linux staging embeds it in the binary (native/scripts/stage-linux.sh, embed_notices) and macOS staging copies it into the app bundle's Resources (native/scripts/stage-macos.sh).

Copyright 2019 The age Authors
Copyright 2019 Google LLC
Copyright 2022 Filippo Valsorda

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

   * Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
   * Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following disclaimer
in the documentation and/or other materials provided with the
distribution.
   * Neither the name of the age project nor the names of its
contributors may be used to endorse or promote products derived from
this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

Copyright 2009 The Go Authors.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

   * Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
   * Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following disclaimer
in the documentation and/or other materials provided with the
distribution.
   * Neither the name of Google LLC nor the names of its
contributors may be used to endorse or promote products derived from
this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

## emojis crate

The emoji names, shortcodes, groups and skin-tone variants baked into emoji.json come from the emojis crate version 0.9.1 by Ross MacArthur (https://github.com/rossmacarthur/emojis). The crate is licensed under the MIT License and the Unicode License v3; both texts as shipped in the crate are reproduced below. The generated file is native/assets/generated/emoji.json (1,923 rows); the crate itself is generation-time data provenance only and is not linked into the app.

MIT License

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

UNICODE LICENSE V3

COPYRIGHT AND PERMISSION NOTICE

Copyright © 1991-2023 Unicode, Inc.

NOTICE TO USER: Carefully read the following legal agreement. BY
DOWNLOADING, INSTALLING, COPYING OR OTHERWISE USING DATA FILES, AND/OR
SOFTWARE, YOU UNEQUIVOCALLY ACCEPT, AND AGREE TO BE BOUND BY, ALL OF THE
TERMS AND CONDITIONS OF THIS AGREEMENT. IF YOU DO NOT AGREE, DO NOT
DOWNLOAD, INSTALL, COPY, DISTRIBUTE OR USE THE DATA FILES OR SOFTWARE.

Permission is hereby granted, free of charge, to any person obtaining a
copy of data files and any associated documentation (the "Data Files") or
software and any associated documentation (the "Software") to deal in the
Data Files or Software without restriction, including without limitation
the rights to use, copy, modify, merge, publish, distribute, and/or sell
copies of the Data Files or Software, and to permit persons to whom the
Data Files or Software are furnished to do so, provided that either (a)
this copyright and permission notice appear with all copies of the Data
Files or Software, or (b) this copyright and permission notice appear in
associated Documentation.

THE DATA FILES AND SOFTWARE ARE PROVIDED "AS IS", WITHOUT WARRANTY OF ANY
KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT OF
THIRD PARTY RIGHTS.

IN NO EVENT SHALL THE COPYRIGHT HOLDER OR HOLDERS INCLUDED IN THIS NOTICE
BE LIABLE FOR ANY CLAIM, OR ANY SPECIAL INDIRECT OR CONSEQUENTIAL DAMAGES,
OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS,
WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION,
ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THE DATA
FILES OR SOFTWARE.

Except as contained in this notice, the name of a copyright holder shall
not be used in advertising or otherwise to promote the sale, use or other
dealings in these Data Files or Software without prior written
authorization of the copyright holder.

## Lucide icons

The SVG icons in native/assets/lucide/ (app-window, bookmark-plus, clipboard, clipboard-x, cloud, cpu, eye-off, face-slightly-smiling, film, folder-git-2, git-pull-request, hash, key-round, link, refresh-cw, settings, square-terminal, trash, triangle-exclamation-point and video) are Lucide icons under the ISC License, Copyright (c) 2026 Lucide Icons and Contributors. They are the classic-theme sources recorded in native/assets/manifest.json (classic_sources). Several Lucide icons are derived from the Feather project (MIT License, Copyright (c) 2013-present Cole Bemis); the derived-icon list and that MIT text are in native/assets/lucide/LICENSE, which Linux staging embeds alongside this file, so the full Lucide license file is not duplicated here.

ISC License

Copyright (c) 2026 Lucide Icons and Contributors

Permission to use, copy, modify, and/or distribute this software for any
purpose with or without fee is hereby granted, provided that the above
copyright notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.

## Meeting provider logos

The SVG logos in native/assets/meeting/ (meet, slack, teams and zoom) come from Iconify Logos 1.2.4 (gilbarbara/logos, https://github.com/gilbarbara/logos), extracted verbatim from the approved meeting-reminder design. They are CC0 1.0 Universal (no attribution required); the full CC0 text and provenance note are in native/assets/meeting/LICENSE, which Linux staging embeds alongside this file. All product names and logos are trademarks of their respective owners; use here is nominative only.

## Generated assets provenance (resvg and rune-wgsl)

The 357 files under native/assets/generated/ are hash-pinned in native/assets/manifest.json. The 24 Blood icons in native/assets/generated/blood/ were prepared offline as 56 × 56 RGBA images from original relief-print SVGs in native/assets/themes/blood/. The visual direction draws on https://blood-lang.org/ without copying its assets.

The 333 files at baseline 4a7e154c7b06830684140dcfd6369220a9809c31 were produced by the retired Rust generator sigil-icons 0.1.0 (manifest pinned_from: emojis 0.9.1, resvg 0.51.0, serde_json 1.0.157, rune-wgsl at e3d4646f; historical only). The app links neither tool below. Standard builds verify the checked-in outputs with native/scripts/verify-assets.py.

The resvg crate version 0.51.0 (default-features = false, as pinned in the retired native/icons/Cargo.toml) rasterized the baseline SVG sources (the Lucide icons, the project theme SVGs under native/assets/themes/ and the meeting logos) into the retained RGBA files. No resvg code is shipped or linked; the outputs are rasterizations of inputs licensed in the entries above. The crate is licensed Apache-2.0 OR MIT (crates.io metadata for resvg 0.51.0); the MIT text follows.

MIT License

Copyright 2017 the Resvg Authors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without
limitation the rights to use, copy, modify, merge, publish, distribute,
sublicense, and/or sell copies of the Software, and to permit persons to whom
the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

The celebration .metal files in native/assets/generated/celebration/ are translations of the project-authored WGSL in native/assets/celebration/ (the prelude plus the effect bodies, in the order recorded in native/assets/manifest.json), made at generation time by the rune-wgsl crate version 0.0.1 from https://github.com/anomalyco/rune at revision e3d4646fecabbf0f40554cc13dc5ba7749964a4d (msl feature only, as pinned in the retired native/icons/Cargo.toml). The translator was build-time only, is never linked into the app, and is no longer used now that its outputs are retained and hash-pinned. The crate is licensed under the MIT License, Copyright (c) 2026 Anomaly; the text is reproduced in the Switchblade entry above and shared with it and with Blood.
