// Makes the two files for Windows out of the finished programs: a ZIP that needs no installation, and an installer.
//
//   node packaging/windows/pack.mjs FOLDER OUT
//
// FOLDER holds Kaeru.exe, kaeru-service.exe, WebView2Loader.dll and bin/kaeru.exe. The installer needs makensis from NSIS 3; its
// path can be given in MAKENSIS. The ZIP needs nothing.
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { basename, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { crc32, deflateRawSync } from 'node:zlib';

const here = fileURLToPath(new URL('.', import.meta.url));
const [from, out] = process.argv.slice(2).map((p) => resolve(p));
if (!out) throw new Error('node pack.mjs FOLDER-WITH-THE-PROGRAMS FOLDER-FOR-THE-RESULT');
const version = /^version = "(.+)"$/m.exec(readFileSync(join(here, '../../Cargo.toml'), 'utf8'))[1];
const programs = ['Kaeru.exe', 'kaeru-service.exe', 'WebView2Loader.dll', 'bin/kaeru.exe'];
const note = `This folder makes Kaeru portable. As long as it is here, beside Kaeru.exe, everything that
Kaeru remembers is in it: settings, history, saved copies and backups. Nothing is put
anywhere else on the computer.

Take the whole Kaeru folder with you, on a USB drive for example. Before you unplug it,
end Kaeru with a right click on the frog beside the clock.

The folders pc-... belong to one computer each. What is in them is sealed there: what you
copied, passwords for offsite backups, and the connections to your phone and your other
computers. Nobody can read them anywhere else, and neither can you.

Without this folder Kaeru keeps its notes in %LOCALAPPDATA%\\Kaeru.
`.replaceAll('\n', '\r\n');

/** A ZIP as everybody can open it. The same programs always give the same file. */
function zip(files) {
  const [body, list] = [[], []];
  let at = 0;
  const day = ((2026 - 1980) << 9) | (1 << 5) | 1;
  for (const [name, bytes] of files) {
    const [title, packed] = [Buffer.from(name), deflateRawSync(bytes, { level: 9 })];
    const head = Buffer.alloc(26);
    head.writeUInt16LE(20, 0);
    head.writeUInt16LE(0x800, 2);
    head.writeUInt16LE(8, 4);
    head.writeUInt16LE(day, 8);
    head.writeUInt32LE(crc32(bytes), 10);
    head.writeUInt32LE(packed.length, 14);
    head.writeUInt32LE(bytes.length, 18);
    head.writeUInt16LE(title.length, 22);
    const place = Buffer.alloc(14);
    place.writeUInt32LE(at, 10);
    body.push(Buffer.from('PK\x03\x04', 'latin1'), head, title, packed);
    list.push(Buffer.from('PK\x01\x02\x14\x00', 'latin1'), head, place, title);
    at += 4 + head.length + title.length + packed.length;
  }
  const names = Buffer.concat(list);
  const end = Buffer.alloc(22);
  end.write('PK\x05\x06', 'latin1');
  end.writeUInt16LE(files.length, 8);
  end.writeUInt16LE(files.length, 10);
  end.writeUInt32LE(names.length, 12);
  end.writeUInt32LE(at, 16);
  return Buffer.concat([...body, names, end]);
}

mkdirSync(out, { recursive: true });
const portable = join(out, `Kaeru-${version}-portable.zip`);
const setup = join(out, `Kaeru-${version}-setup.exe`);
const text = (p) => Buffer.from(readFileSync(join(here, p), 'utf8').replaceAll('\r\n', '\n').replaceAll('\n', '\r\n'));
writeFileSync(portable, zip([...programs.map((p) => [`Kaeru/${p}`, readFileSync(join(from, p))]), ['Kaeru/License.txt', text('../../LICENSE')], ['Kaeru/Licences.txt', text('../licences.txt')], ['Kaeru/data/Read me.txt', Buffer.from(note)]]));
const words = { VERSION: version, FROM: from, HERE: here.replace(/[\\/]$/, ''), OUT: setup };
execFileSync(process.env.MAKENSIS ?? 'makensis', ['-V2', '-INPUTCHARSET', 'UTF8', ...Object.entries(words).map(([k, v]) => `-D${k}=${v}`), join(here, 'kaeru.nsi')], { stdio: 'inherit' });
const sums = [portable, setup].map((f) => `${createHash('sha256').update(readFileSync(f)).digest('hex')}  ${basename(f)}`);
writeFileSync(join(out, 'SHA256SUMS.txt'), sums.join('\n') + '\n');
for (const f of [portable, setup]) console.log(basename(f), (statSync(f).size / 1e6).toFixed(1), 'MB');
