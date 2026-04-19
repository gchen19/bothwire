import { useState, useCallback } from "react";

export interface PanelVisibility {
  showDialog: boolean;
  showSidebar: boolean;
  showHexView: boolean;
  showDecoder: boolean;
  showScript: boolean;
  showMacroList: boolean;
  showMacroEditor: boolean;
  showRouter: boolean;
  showModbus: boolean;
}

export interface PanelActions {
  setShowDialog: (v: boolean) => void;
  setShowSidebar: (v: boolean) => void;
  setShowHexView: (v: boolean) => void;
  setShowDecoder: (v: boolean) => void;
  setShowScript: (v: boolean) => void;
  setShowMacroList: (v: boolean) => void;
  setShowMacroEditor: (v: boolean) => void;
  setShowRouter: (v: boolean) => void;
  setShowModbus: (v: boolean) => void;
  toggleHexView: () => void;
  toggleDecoder: () => void;
  toggleScript: () => void;
  toggleMacroList: () => void;
  toggleModbus: () => void;
}

export default function usePanelVisibility(): PanelVisibility & PanelActions {
  const [showDialog, setShowDialog] = useState(false);
  const [showSidebar, setShowSidebar] = useState(true);
  const [showHexView, setShowHexView] = useState(false);
  const [showDecoder, setShowDecoder] = useState(false);
  const [showScript, setShowScript] = useState(false);
  const [showMacroList, setShowMacroList] = useState(false);
  const [showMacroEditor, setShowMacroEditor] = useState(false);
  const [showRouter, setShowRouter] = useState(false);
  const [showModbus, setShowModbus] = useState(false);

  const toggleHexView = useCallback(() => setShowHexView((v) => !v), []);
  const toggleDecoder = useCallback(() => setShowDecoder((v) => !v), []);
  const toggleScript = useCallback(() => setShowScript((v) => !v), []);
  const toggleMacroList = useCallback(() => setShowMacroList((v) => !v), []);
  const toggleModbus = useCallback(() => setShowModbus((v) => !v), []);

  return {
    showDialog, setShowDialog,
    showSidebar, setShowSidebar,
    showHexView, setShowHexView,
    showDecoder, setShowDecoder,
    showScript, setShowScript,
    showMacroList, setShowMacroList,
    showMacroEditor, setShowMacroEditor,
    showRouter, setShowRouter,
    showModbus, setShowModbus,
    toggleHexView,
    toggleDecoder,
    toggleScript,
    toggleMacroList,
    toggleModbus,
  };
}
