import icon from "../assets/icon.png";
import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { isNative } from "./lib/bridge";
import { Modal } from "./ui";
import "./about-modal.css";

export function AboutModal({version, onClose}: {version: string; onClose: () => void}) {
  const [displayIcon, setDisplayIcon] = useState(icon);
  useEffect(() => {
    let active = true;
    if (isNative()) void invoke<string | null>("application_icon").then(value => {
      if (active && value?.startsWith("data:image/png;base64,")) setDisplayIcon(value);
    }).catch(() => {});
    return () => { active = false; };
  }, []);
  return <Modal title="About hStudio" onClose={onClose} className="about-modal">
    <div className="about-app">
      <img src={displayIcon} width={80} height={80} alt=""/>
      <h2>hStudio</h2>
      <p className="about-version">Version {version}</p>
      <p className="about-dedication">Bestowed upon mankind, in the name of open source, by hammon5tl.</p>
    </div>
  </Modal>;
}
