//! プレビューの右端に出す、スクロールの位置を示すつまみの位置と長さ。GPUI に依存しない。
//!
//! - 中身が見えている高さに収まるときは出さない
//! - つまみの長さは、見えている高さに対する中身の高さの割合にする。ただし [`MIN_THUMB`] より短くしない
//!   （何万字もある中身でも、つまみが見えなくならないように）
//! - つまみの位置は、スクロールした量に比例させる。一番上なら上端、一番下なら下端に着く

/// つまみの長さの下限
pub const MIN_THUMB: f32 = 24.;

/// つまみの、溝（見えている高さと同じ長さ）の上端からの位置と長さ
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thumb {
    pub top: f32,
    pub height: f32,
}

/// 見えている高さ `viewport`、中身の高さ `content`、上からスクロールした量 `scrolled`（0 以上）から、つまみを決める。
/// 中身が収まっていれば None
pub fn thumb(viewport: f32, content: f32, scrolled: f32) -> Option<Thumb> {
    if viewport <= 0. || content <= viewport + 0.5 {
        return None;
    }
    let height = (viewport * viewport / content).clamp(MIN_THUMB.min(viewport), viewport);
    let max_scroll = content - viewport;
    let ratio = (scrolled / max_scroll).clamp(0., 1.);
    Some(Thumb {
        top: (viewport - height) * ratio,
        height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_thumb_when_the_content_fits() {
        assert_eq!(thumb(400., 300., 0.), None);
        assert_eq!(thumb(400., 400., 0.), None);
        // 端数のずれ（描画の丸め）では出さない
        assert_eq!(thumb(400., 400.3, 0.), None);
        // まだ大きさが決まっていない（高さ 0）ときも出さない
        assert_eq!(thumb(0., 300., 0.), None);
    }

    #[test]
    fn the_thumb_is_as_long_as_the_visible_share() {
        // 中身が見えている高さの 2 倍なら、つまみは溝の半分
        assert_eq!(
            thumb(400., 800., 0.),
            Some(Thumb {
                top: 0.,
                height: 200.
            })
        );
    }

    #[test]
    fn the_thumb_follows_the_scroll_position() {
        // 中身 800、見えている高さ 400 なら、スクロールできるのは 400。半分（200）なら、つまみは残りの溝 200 の半分の 100
        assert_eq!(thumb(400., 800., 200.).unwrap().top, 100.);
        // 一番下までスクロールすると、つまみの下端が溝の下端に着く
        let bottom = thumb(400., 800., 400.).unwrap();
        assert_eq!(bottom.top + bottom.height, 400.);
        // 範囲の外の値（弾むスクロールなど）は端に寄せる
        assert_eq!(thumb(400., 800., -30.).unwrap().top, 0.);
        assert_eq!(thumb(400., 800., 999.).unwrap().top, 200.);
    }

    #[test]
    fn very_long_content_keeps_a_visible_thumb() {
        let t = thumb(400., 400_000., 0.).unwrap();
        assert_eq!(t.height, MIN_THUMB);
        let end = thumb(400., 400_000., 399_600.).unwrap();
        assert_eq!(end.top, 400. - MIN_THUMB);
    }
}
