import {Button, Modal} from "./ui";

export function TailscaleBeforeLoginDialog({onClose, onContinue}: {
  onClose: () => void;
  onContinue: () => void;
}) {
  return <Modal title="Set up Tailscale before login" onClose={onClose}
    description="Install the system networking component included with Llama Deck."
    footer={<><Button onClick={onClose}>Cancel</Button><Button variant="primary" onClick={onContinue}>Continue</Button></>}>
    <p className="form-help">macOS will request administrator permission. Your current Tailscale connection pauses during setup; sign in in the browser if requested.</p>
    <p className="form-help">The computer may receive a new Tailscale address. If it changes, update your harness connection and pair your phone again from Chat remotely.</p>
  </Modal>;
}
