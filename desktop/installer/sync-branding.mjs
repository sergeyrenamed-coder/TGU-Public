// Derive every Windows/Desktop icon from the Android launcher vector.
// The Android resource is the canonical source; do not hand-edit a second mark.
import fs from 'node:fs';
import sharp from 'sharp';
import pngToIco from 'png-to-ico';

const androidPath = '../android/app/src/main/res/drawable/ic_launcher.xml';
const xml = fs.readFileSync(androidPath, 'utf8');
const root = xml.match(/<vector\b([^>]*)>/);
const pathNodes = [...xml.matchAll(/<path\b([^>]*)\/>/g)].map(match => match[1]);
if (!root || pathNodes.length !== 2) throw new Error('Unsupported Android launcher icon structure.');

function attr(source, name) {
  const marker = name + '="';
  const start = source.indexOf(marker);
  if (start < 0) return null;
  const end = source.indexOf('"', start + marker.length);
  return end < 0 ? null : source.slice(start + marker.length, end);
}
const viewportWidth = Number(attr(root[1], 'android:viewportWidth'));
const viewportHeight = Number(attr(root[1], 'android:viewportHeight'));
const backgroundPath = attr(pathNodes[0], 'android:pathData');
const foregroundPath = attr(pathNodes[1], 'android:pathData');
const backgroundColor = attr(pathNodes[0], 'android:fillColor');
const foregroundColor = attr(pathNodes[1], 'android:fillColor');
const fillType = attr(pathNodes[1], 'android:fillType');
if (viewportWidth !== 512 || viewportHeight !== 512 ||
    backgroundColor !== '#FF000000' || foregroundColor !== '#FFFFFFFF' ||
    fillType !== 'evenOdd' || !backgroundPath || !foregroundPath) {
  throw new Error('Android launcher icon changed; review desktop branding generation before continuing.');
}
const svg = Buffer.from(
  '<svg xmlns="http://www.w3.org/2000/svg" width="512" height="512" viewBox="0 0 512 512">' +
  '<path d="' + backgroundPath + '" fill="#000000"/>' +
  '<path d="' + foregroundPath + '" fill="#ffffff" fill-rule="evenodd"/>' +
  '</svg>'
);
fs.mkdirSync('public', { recursive: true });
fs.writeFileSync('public/tgu-icon.svg', svg);
fs.mkdirSync('src-tauri/icons', { recursive: true });
const sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256];
const images = await Promise.all(sizes.map(size =>
  sharp(svg).resize(size, size, { fit: 'fill', kernel: 'lanczos3' }).png().toBuffer()
));
fs.writeFileSync('src-tauri/icons/icon.ico', await pngToIco(images));
console.log('Generated TGU Desktop icon from Android launcher:', sizes.join(', '));
