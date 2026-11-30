# Bundled embedding model

Desktop builds run `src-tauri/scripts/fetch-embedding-model.mjs` before packaging.
It fetches the three files required by BAAI's `bge-small-en-v1.5` model (134 MB)
from a pinned revision and checks their SHA-256 digests. Verified files can be
reused in later builds offline. To prepare a build machine in advance, run:

```sh
node src-tauri/scripts/fetch-embedding-model.mjs
```

The installer places these files in `models/bge-small-en-v1.5` under Tauri's
resource directory. On first launch, Comail copies them to the user's data
directory for local search. Development runs can download a missing model on
demand. Choosing a different model in Settings also requires a download.

[Model and license](https://huggingface.co/BAAI/bge-small-en-v1.5/tree/5c38ec7c405ec4b44b94cc5a9bb96e735b38267a)
· [FlagEmbedding license](https://github.com/FlagOpen/FlagEmbedding/blob/897baa67c0ffddbfccf4e6776ff55310d67809d4/LICENSE)

MIT License

Copyright (c) 2022 staoxiao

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
