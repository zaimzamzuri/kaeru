# Helping

## Without writing code

Use Kaeru and [tell us](https://github.com/zaimzamzuri/kaeru/issues/new) what went well and what did not. Good to know for us: which Windows, which kind of drive, and what the window said.

**Look over what you paste.** Names of files and folders can say a lot about you, and a password or a recovery key never belongs into an issue.

Found a hole in the safety? Please [report it in private](https://github.com/zaimzamzuri/kaeru/security/advisories/new).

## With code

- How to build and check it stands in the [readme](README.md#build-it). How it is put together: [Architecture](docs/architecture.md). Why it is so: [Decisions](docs/decisions).
- One topic for each change, and a test for each fault you fix. Tests work only on files that they made themselves.
- What changes for users goes into the documents in the same change. [FEATURES.md](docs/FEATURES.md) is the list that the readme and the website are made from.
- Few new dependencies. Their licences have to fit the AGPL-3.0, and `node packaging/notices.mjs` writes them into the list that lies in every package.
- Sign your commits off (`git commit -s`). With that you say that you may give us this code ([DCO](https://developercertificate.org)). There is nothing else to sign, and the code stays yours.

For something large, please open an issue first, so that nobody works for nothing.
