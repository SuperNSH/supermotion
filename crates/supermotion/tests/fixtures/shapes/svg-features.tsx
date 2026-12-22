import { Image, mount, View } from "nsh";
import { AbsoluteFill, Composition, Svg } from "supermotion";

const SOURCES = [
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><defs><linearGradient id="a" gradientTransform="rotate(30)"><stop stop-color="#f00"/><stop offset="60%" stop-color="#0f0"/><stop offset="1" stop-color="#00f" stop-opacity=".25"/></linearGradient></defs><rect x="10" y="20" width="80" height="50" rx="10" fill="url(#a)"/></svg>',
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><defs><radialGradient id="r" cx="30" cy="40" r="50" gradientUnits="userSpaceOnUse" gradientTransform="translate(20 10) scale(1 .5)"><stop stop-color="#ff0"/><stop offset="1" stop-color="#306"/></radialGradient></defs><path d="M5 5h90v90H5z" fill="url(#r)"/></svg>',
  '<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 100 100"><defs><clipPath id="c"><circle cx="50" cy="50" r="30"/><rect width="30" height="30"/></clipPath><rect id="tile" width="50" height="50"/></defs><g clip-path="url(#c)"><use xlink:href="#tile" fill="#e11"/><use xlink:href="#tile" x="50" y="50" fill="#11e"/><use xlink:href="#tile" y="50" transform="translate(5 -5)" fill="#1a1"/></g></svg>',
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><g transform="rotate(20 50 50) scale(.8)" fill="none" stroke="#c0f"><path d="M10 60C30 0 90 0 100 60" stroke-width="8" stroke-dasharray="20 6 4" stroke-dashoffset="5"/><path d="M10 90 L50 70 L90 90" stroke-width="6" stroke-miterlimit="1"/></g></svg>',
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><path fill-rule="evenodd" fill-opacity=".5" fill="#06c" d="M50 5L80 95L5 35H95L20 95Z"/><circle cx="50" cy="55" r="20" opacity=".4" fill="#f80"/><circle cx="20" cy="20" r="9" display="none"/><g visibility="hidden"><circle cx="80" cy="20" r="9"/></g></svg>',
  '<svg id="Layer_1" xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><defs><style>.cls-1,.cls-2{fill:#0a7;}.cls-2{fill:none;stroke:#d06;stroke-width:6px;stroke-linecap:round}#mark{fill:#fb0}</style></defs><rect class="cls-1" x="10" y="10" width="40" height="40"/><path class="cls-2" d="M60 20 90 80"/><circle id="mark" class="cls-1" cx="30" cy="75" r="15"/></svg>',
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><defs><symbol id="s" viewBox="0 0 10 10"><circle cx="5" cy="5" r="5"/></symbol></defs><use href="#s" x="5" y="5" width="40" height="40" fill="#36f"/><svg x="50" y="50" width="45" height="30" viewBox="0 0 30 30" preserveAspectRatio="xMaxYMid slice"><rect width="30" height="30" fill="#fc3"/><path d="M0 0L30 30" stroke="#000" stroke-width="4"/></svg></svg>',
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><defs><linearGradient id="b" x1="40" y1="0" x2="60" y2="10" gradientUnits="userSpaceOnUse" spreadMethod="reflect"><stop stop-color="#fff"/><stop offset="1" stop-color="#906"/></linearGradient><linearGradient id="d" href="#b" spreadMethod="repeat"/></defs><path d="M0 0H100V45H0z" fill="url(#b)"/><path d="M5 75H95" stroke-width="30" stroke="url(#d)"/></svg>',
];

function Scene() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#ffffff" }}>
      {SOURCES.map((source, index) => (
        <>
          <Image
            src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(source)}`}
            style={{ position: "absolute", left: index * 100, top: 0, width: 100, height: 100 }}
          />
          <View style={{ position: "absolute", left: index * 100, top: 100, width: 100, height: 100, overflow: "hidden" }}>
            <Svg src={source} width={100} height={100} draw={1} />
          </View>
        </>
      ))}
    </AbsoluteFill>
  );
}

mount(() => <Composition id="svg-features" width={800} height={200} fps={30} durationInFrames={1} component={Scene} />);
