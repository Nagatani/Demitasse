export default (await import('./h5.mjs')).default.filter(x=>/^(hd\.(while|contFor|foreach)|ol\.(numObjThis|objNum|numRev|dupBI|fieldBox)|di\.)/.test(x[0]));
