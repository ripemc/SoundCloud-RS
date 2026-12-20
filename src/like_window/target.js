// Called again immediately before clicking. A stale footer can refer to an
// entirely different track, and generic Like buttons include recommendations.
function targetLikeButton(track, requested) {
  if (location.origin !== 'https://soundcloud.com') return null;
  const path = raw => {
    if (!raw) return '';
    const url = new URL(raw, location.href);
    return url.origin === location.origin ? url.pathname.replace(/\/+$/, '') : '';
  };
  const page = path(location.href);
  const meta = document.querySelector('meta[property="al:ios:url"], meta[property="al:android:url"]');
  const id = meta?.content?.match(/^soundcloud:\/\/sounds:(\d+)/)?.[1];
  if (!page || (id ? id !== track : page !== path(requested))) return null;
  const footer = document.querySelector('.playbackSoundBadge__titleLink');
  if (path(footer?.href) === page) {
    const button = document.querySelector('.playbackSoundBadge__like');
    if (button && !button.disabled) return button;
  }
  const main = document.querySelector('.listenEngagement .sc-button-like, .listenEngagement__actions .sc-button-like, .soundActions .sc-button-like');
  if (!main || main.disabled || main.closest('.soundList, .soundList__item, .relatedSounds, .playbackSoundBadge, .sidebarModule')) return null;
  return main.closest('.listenEngagement, .listenEngagement__actions, .l-listen-hero') ? main : null;
}
