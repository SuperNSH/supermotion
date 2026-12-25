use std::sync::Arc;

use nsh_scene::{
    DisplayItem, DisplayList,
    display::{ImageItem, Pixels, Size},
};

use crate::{Error, remote};

pub(crate) const CARRIER: &str = "asset:/.supermotion-bake/";

pub(crate) struct Picture {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rgba: Vec<u8>,
}

pub(crate) fn read(rest: &str) -> Result<Picture, String> {
    let unreadable = || format!("\"{rest}\" is not a picture of a bake");
    let mut parts = rest.splitn(3, '/');
    let (Some(key), Some(at), Some(name)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(unreadable());
    };
    let at = at.parse().map_err(|_| unreadable())?;
    let bake = super::shared().by_key(key, remote::current().cache())?;
    let track = bake.track(name).ok_or_else(unreadable)?;
    let rgba = bake.picture(track, at).ok_or_else(unreadable)?;
    Ok(Picture { width: track.width, height: track.height, rgba })
}

pub(crate) fn resolve(list: &mut DisplayList) -> Result<(), Error> {
    let mut failure = None;
    list.visit_mut(&mut |item| {
        if let DisplayItem::Image(image) = item
            && failure.is_none()
            && let Err(error) = fill(image)
        {
            failure = Some(Error::invalid(error));
        }
    });
    failure.map_or(Ok(()), Err)
}

fn fill(image: &mut ImageItem) -> Result<(), String> {
    let Some(rest) = image.key.strip_prefix(CARRIER) else { return Ok(()) };
    let Picture { width, height, rgba } = read(rest)?;
    image.key = Arc::from(format!("supermotion-bake:{rest}"));
    image.natural_size = Some(Size::new(width as f32, height as f32));
    image.pixels = Some(Arc::new(Pixels { width, height, rgba: Arc::new(rgba).into(), premultiplied: false }));
    Ok(())
}
