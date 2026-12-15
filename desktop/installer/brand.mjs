// Reproducible monochrome installer artwork. Inno Setup 6.4 requires BMP.
import fs from 'node:fs';
import sharp from 'sharp';
const out = 'installer/generated/brand';
fs.mkdirSync(out, {recursive:true});
const logo = fs.readFileSync('public/tgu-icon.svg');
const appIcon = await sharp(logo).resize(512,512,{fit:'fill',kernel:'lanczos3'}).png().toBuffer();
fs.writeFileSync(out+'/app-icon.png',appIcon);
const mark = await sharp(appIcon).resize(108,108,{kernel:'lanczos3'}).png().toBuffer();
const badge = await sharp(appIcon).resize(58,58,{kernel:'lanczos3'}).removeAlpha().raw().toBuffer({resolveWithObject:true});
const width=164, height=314;
const artwork = Buffer.from(`<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}" viewBox="0 0 ${width} ${height}">
<rect width="164" height="314" fill="#000"/>
<path d="M18 18h128M18 296h128" stroke="#444" stroke-width="1"/>
<text x="82" y="181" fill="#fff" font-family="Arial,sans-serif" font-size="31" font-weight="700" text-anchor="middle">TGU</text>
<text x="82" y="201" fill="#bbb" font-family="Arial,sans-serif" font-size="11" letter-spacing="3" text-anchor="middle">DESKTOP</text>
<text x="82" y="273" fill="#999" font-family="Arial,sans-serif" font-size="10" text-anchor="middle">RNMDTEAM</text>
</svg>`);
const panel = await sharp(artwork).composite([{input:mark,left:28,top:49}]).removeAlpha().raw().toBuffer({resolveWithObject:true});
function bmp(name, {data,info}) {
  const {width:w,height:h,channels:c}=info;
  if(c!==3) throw Error('Expected RGB artwork');
  const stride=(w*3+3)&~3;
  const file=Buffer.alloc(54+stride*h);
  file.write('BM'); file.writeUInt32LE(file.length,2); file.writeUInt32LE(54,10);
  file.writeUInt32LE(40,14); file.writeInt32LE(w,18); file.writeInt32LE(h,22);
  file.writeUInt16LE(1,26); file.writeUInt16LE(24,28); file.writeUInt32LE(stride*h,34);
  for(let y=0;y<h;y++) for(let x=0;x<w;x++){
    const i=((h-1-y)*w+x)*3, j=54+y*stride+x*3;
    file[j]=data[i+2];file[j+1]=data[i+1];file[j+2]=data[i];
  }
  fs.writeFileSync(out+'/'+name,file);
}
bmp('welcome.bmp',panel);bmp('header.bmp',badge);
