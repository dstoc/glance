use super::*;

#[test]
fn opacity_preserves_the_source_and_scales_every_premultiplied_channel() {
    let pixels = [0, 0, 0, 0, 120, 63, 10, 180, 255, 0, 255, 255];
    assert!(matches!(with_opacity(&pixels, 255), Cow::Borrowed(p) if p == pixels));
    assert_eq!(&*with_opacity(&pixels, 0), &[0; 12]);
    assert_eq!(
        &*with_opacity(&pixels, 128),
        &[0, 0, 0, 0, 60, 32, 5, 90, 128, 0, 128, 128]
    );
}
