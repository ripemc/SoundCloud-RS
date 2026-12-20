const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const source = fs.readFileSync('src/like_window/target.js', 'utf8');
const url = 'https://soundcloud.com/artist/song';
const footerButton = {};
const pageButton = { closest: s => s.startsWith('.listenEngagement') };
function select(player, page, id='123', href=url) {
  const document = { querySelector(s) {
    if (s.startsWith('meta')) return id && {content:'soundcloud://sounds:'+id};
    if (s.endsWith('titleLink')) return player && {href:player};
    if (s.endsWith('__like')) return footerButton;
    if (s.startsWith('.listenEngagement')) return page;
    throw new Error('Unscoped selector');
  }};
  return vm.runInNewContext(source+'\ntargetLikeButton("123",requested)',{URL,location:new URL(href),document,requested:url});
}
assert.equal(select(url+'/?in=set',pageButton),footerButton);
assert.equal(select(url+'-other',pageButton),pageButton);
assert.equal(select(null,pageButton),pageButton);
assert.equal(select(url+'-other',null),null);
assert.equal(select(url,pageButton,'456'),null);
assert.equal(select(null,{closest:()=>true}),null);
assert.equal(select(url,pageButton,'123','https://example.org/artist/song'),null);
assert.equal(select(null,pageButton,null,url+'-other'),null);
assert.equal(select(null,pageButton,null),pageButton);
console.log('9 target selection checks passed');
