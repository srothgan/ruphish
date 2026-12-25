// jsdom has no Popover API. Models the parts anchored panels rely on, including its errors.
export function installTopLayer(win) {
  const open = new Set();
  const requirePopover = (element) => {
    if (!element.popover) {
      throw new win.DOMException('Not a popover', 'NotSupportedError');
    }
  };
  win.HTMLElement.prototype.showPopover = function () {
    requirePopover(this);
    if (!this.isConnected) {
      throw new win.DOMException('Disconnected popover', 'InvalidStateError');
    }
    open.add(this);
  };
  win.HTMLElement.prototype.hidePopover = function () {
    requirePopover(this);
    open.delete(this);
  };
  return open;
}
