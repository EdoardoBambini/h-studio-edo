import icon from "../assets/icon.svg";
import { Modal } from "./ui";
import "./about-modal.css";

export function AboutModal({version, onClose}: {version: string; onClose: () => void}) {
  return <Modal title="About hStudio" onClose={onClose} className="about-modal">
    <div className="about-app">
      <img src={icon} width={80} height={80} alt=""/>
      <h2>hStudio</h2>
      <p className="about-version">Version {version}</p>
      <p className="about-dedication">Bestowed upon mankind, in the name of open source, by hammon5tl.</p>
    </div>
  </Modal>;
}
