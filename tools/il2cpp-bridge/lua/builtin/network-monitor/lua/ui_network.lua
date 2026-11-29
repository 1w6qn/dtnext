function DTNEXT_UI_NETWORK(M,U,C,pages)
  local box,make_image,label,button,tint,clock,text,active=U.box,U.make_image,U.label,U.button,U.tint,U.clock,U.text,U.active
  local NETWORK_ROWS,compact=C.networkRows,C.compact
  function M:NetworkCommand(action,payload)
    local plugin=(DTNEXT_PLUGINS or {})['network-monitor']
    if not plugin or type(plugin.command)~='function' then return nil,'等待网络插件加载' end
    local ok,result,err=pcall(plugin.command,plugin,action,payload or {})
    if not ok then return nil,tostring(result) end
    return result,err
  end
  local function exportDirectory()
    local mgr=DTNEXT_MANAGER
    local cfg=mgr and mgr:Get('network-monitor')
    return cfg and cfg.exportDir or ''
  end
  function M:SetNetworkExportDirectory(fromClipboard)
    local path=''
    if fromClipboard then
      local ok,value=pcall(function() return CS.UnityEngine.GUIUtility.systemCopyBuffer end)
      if ok and type(value)=='string' then
        path=value:match('^%s*(.-)%s*$'):gsub('^"(.*)"$','%1')
      end
      local result,err=M:NetworkCommand('validate-export-directory',{directory=path})
      if not result then
        M.networkPathError=tostring(err or '请先复制本机的绝对目录路径')
        M.dirty=true; M.nextRefresh=0; return
      end
      path=result.directory
    end
    local mgr=DTNEXT_MANAGER
    local ok,err
    if mgr then ok,err=mgr:SetOption('network-monitor','exportDir',path) end
    M.networkPathError=not ok and tostring(err or '无法保存导出目录') or nil
    M.dirty=true; M.nextRefresh=0
  end
  function M:NetworkAction(action,payload)
    if action=='export' then
      local path=exportDirectory()
      if path~='' and (M.networkCache or {}).httpBodyLimitKb~=nil then payload.directory=path end
    end
    local result,err=M:NetworkCommand(action,payload)
    M.networkError=not result and tostring(err or '网络操作失败') or nil
    if action=='clear' and result then M.networkDetailSeq=nil; M.networkDetail=nil end
    M.nextNetwork=0; M.dirty=true; M.nextRefresh=0
  end
  function M:RefreshNetwork()
    if not M.visible or M.networkMode=='settings' or clock()<M.nextNetwork then return end
    M.nextNetwork=clock()+1
    local result,err=M:NetworkCommand('list',{limit=5})
    if not result then M.networkError=tostring(err or '无法读取网络记录'); return end
    M.networkCache=result; M.networkError=nil
    if M.networkDetailSeq then
      local detail,detailError=M:NetworkCommand('detail',{seq=M.networkDetailSeq,previewBytes=512})
      M.networkDetail=detail
      if not detail then M.networkError=tostring(detailError or '该记录已被淘汰，请返回列表') end
    end
  end
  function M:PaintNetwork(records)
    active(M.networkToggle.go,M.selected=='network-monitor')
    text(M.networkToggle.label,records and '网络设置' or '查看记录')
    active(M.networkSummaryText.gameObject,records)
    for _,b in ipairs({M.networkClear,M.networkHar,M.networkJson,M.networkBack}) do active(b.go,records) end
    local cache=M.networkCache or {}; local entries=cache.entries or {}
    -- UI-only reloads may run on old bridge DLLs that cannot use custom paths.
    local showPath=records and M.networkDetailSeq==nil and cache.httpBodyLimitKb~=nil
    active(M.networkPath.gameObject,showPath)
    active(M.networkPastePath.go,showPath); active(M.networkDefaultPath.go,showPath)
    local path=exportDirectory()
    text(M.networkPath,compact(M.networkPathError or ('导出目录：'..(path~='' and path or '默认')),110))
    -- Empty state and selected detail share the same panel. Resolve visibility once.
    local showDetail=records and (M.networkDetailSeq~=nil or #entries==0)
    active(M.networkDetailText.gameObject,showDetail)
    active(M.networkDetailBox.gameObject,showDetail)
    local export=cache.export or {}
    local tcpCapture=cache.tcpCapture or {}; local warnings=tcpCapture.warnings or {}
    local partial=cache.installErrors and #cache.installErrors>0 and ('部分采集不可用：'..table.concat(cache.installErrors,'; ')) or nil
    local associationNote=#warnings>0 and ('TCP 关联提示：'..tostring(warnings[1])) or nil
    local note=M.networkError and ('错误：'..M.networkError) or (export.busy and '正在后台导出…'
      or (export.error and ('导出失败：'..export.error) or (export.path and ('已导出：'..export.path)
      or partial or associationNote or 'JSON 包含 TCP；HAR 仅 HTTP；点击一行查看详情')))
    local sdk=cache.hgsdkCapture
    if sdk and sdk.enabled then note='HGSDK '..(sdk.installed and '就绪' or (sdk.waitingForModules and '等待模块加载' or '入口不可用'))..'  ·  '..note end
    text(M.networkSummaryText,compact(note,150))
    text(M.networkBack.label,M.networkDetailSeq and '返回列表' or '刷新记录')
    for i,row in ipairs(M.networkRows) do
      local entry=records and not M.networkDetailSeq and entries[i] or nil
      row.seq=entry and entry.seq
      active(row.go,entry~=nil)
      if entry then
        if entry.kind=='tcp' then
          local packet=entry.tcp or {}
          local direction=packet.direction=='send' and '发送（序列化观测）' or (packet.direction=='receive' and '接收' or tostring(packet.event or '事件'))
          local endpoint=packet.remoteEndpoint and packet.remoteEndpoint~='' and ('目标 '..packet.remoteEndpoint) or ('连接 '..tostring(packet.connectionId or '—'))
          text(row.label,compact(string.format('TCP %s  %s B  ID %s  %s',direction,
            tostring(packet.byteLength or 0),tostring(packet.messageType or '—'),endpoint),170))
        else
          local status=entry.state=='pending' and '等待' or tostring(entry.status or entry.state or '—')
          local duration=entry.durationMs and (tostring(entry.durationMs)..'ms') or '…'
          local method=(entry.transport=='hgsdk-qt' and 'HGSDK ' or '')..(entry.method or 'POST')
          text(row.label,compact(string.format('%s  %s  %s  %s',method,status,duration,entry.url or ''),170))
        end
      end
    end
    if records then
      local status=string.format('%s  ·  HTTP %d  TCP %d  等待 %d  失败 %d  淘汰 %d',
        cache.enabled and '监控中' or '已停止',cache.httpTotal or cache.total or 0,cache.tcpTotal or 0,
        cache.pending or 0,cache.failed or 0,cache.dropped or 0)
      if cache.tcpCapture then
        status=status..string.char(10)..string.format('TCP 原生观测 %s  ·  丢弃 %s  无效 %s  待转存 %s  关联提示 %d',
          tostring(tcpCapture.observed or 0),tostring(tcpCapture.dropped or 0),tostring(tcpCapture.invalid or 0),
          tostring(tcpCapture.pending or 0),#warnings)
      end
      text(M.detailStatus,status)
      if not M.networkDetailSeq and #entries==0 then
        text(M.networkDetailText,cache.enabled and '等待客户端的 HTTP 请求或 TCP 消息…'
          or '启用网络插件后开始监控。默认只记录元数据；HTTP 正文与不脱敏的 TCP 原始正文分别按需开启。')
      elseif M.networkDetailSeq then
        local e=M.networkDetail
        if e then
          local newline=string.char(10)
          if e.kind=='tcp' then
            local packet=e.tcp or {}
            local direction=packet.direction=='send' and '发送（序列化观测）' or (packet.direction=='receive' and '接收' or '事件')
            local stage=packet.stage=='stream' and 'TCP 流片段' or '应用层消息'
            local payload=packet.payloadCaptured and ('HEX '..compact(packet.payloadHex or '',160)) or '未采集原始正文'
            if packet.payloadTruncated then payload=payload..'（已截断，仅前缀）' end
            local localEndpoint=packet.localEndpoint and packet.localEndpoint~='' and packet.localEndpoint or '未知本地端点'
            local remoteEndpoint=packet.remoteEndpoint and packet.remoteEndpoint~='' and packet.remoteEndpoint or '未知'
            local detail={
              compact(string.format('TCP %s  ·  %s  ·  消息 ID %s',direction,stage,tostring(packet.messageType or '—')),150),
              compact('连接 '..tostring(packet.connectionId or '—')..'  ·  '..tostring(packet.source or ''),150),
              compact('本地 '..localEndpoint..'  ·  配置目标 '..remoteEndpoint,150),
              string.format('事件 %s  ·  %s B  ·  发送累计 %s B / 接收累计 %s B',tostring(packet.event or 'data'),
                tostring(packet.byteLength or 0),tostring(cache.tcpSentBytes or 0),tostring(cache.tcpReceivedBytes or 0)),
              payload,'发送为序列化观测，不代表送达；配置目标不代表已连接。',
              'TCP 原始正文不自动脱敏；完整记录请导出 JSON，HAR 不含 TCP。'
            }
            if #warnings>0 then detail[#detail+1]=compact('关联提示：'..tostring(warnings[1]),180) end
            text(M.networkDetailText,table.concat(detail,newline))
          else
            local request,response=e.request or {},e.response or {}
            local function body(message)
              if message.bodyScope=='qt-unread-buffer' and message.bodyCaptured then return '完成时未读缓冲区：'..compact(message.body or '',160) end
              local bytes=message.bodyBytesKnown==false and '未知' or tostring(message.bodyBytes or 0)
              if message.bodyTruncated then return '超限已省略（'..bytes..' B）' end
              if not message.bodyCaptured then return '未采集正文（'..bytes..' B）' end
              return compact(message.body or '',140)
            end
            text(M.networkDetailText,table.concat({
              compact((e.method or 'POST')..'  '..(e.url or ''),120),
              string.format('状态 %s  ·  %s ms  ·  %s',tostring(e.status or '—'),tostring(e.durationMs or '—'),
                e.error=='response_unavailable' and '响应已释放' or (e.timing=='observed-poll' and 'Unity 轮询' or (e.state or ''))),
              '请求  '..body(request),'响应  '..body(response),'完整的脱敏正文可在导出文件查看。'
            },newline))
          end
        else text(M.networkDetailText,'该记录暂不可用，请返回列表。') end
      end
    end
  end
  local function reset() M.networkMode='records'; M.networkDetailSeq=nil; M.networkDetail=nil; M.nextNetwork=0 end
  reset()
  pages:register('network-monitor',{
    watermark='NETWORK',section='MODULE  ·  网络',reset=reset,buttons={'networkRows'},
    fields={'networkSummaryText','networkDetailText','networkDetailBox'},
    active=function() return M.networkMode~='settings' end,
    build=function(X,CW,W,A)
      M.networkRows={}
      M.networkToggle=button('NetworkMode',W-352,112,160,40,'网络设置',function()
        M.networkMode=M.networkMode=='settings' and 'records' or 'settings'; M.nextNetwork=0; M.dirty=true; M.nextRefresh=0
      end,{size=16})
      M.networkSummaryText=label('NetworkSummary',X,250,CW,26,13,'muted',A.MiddleLeft)
      M.networkSummaryText.supportRichText=false; M.networkSummaryText.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
      for i=1,NETWORK_ROWS do
        local row=button('NetworkRequest'..i,X,282+(i-1)*44,CW,38,'',function()
          local seq=M.networkRows[i].seq
          if seq then M.networkDetailSeq=seq; M.nextNetwork=0; M.dirty=true; M.nextRefresh=0 end
        end,{style='tab',align=A.MiddleLeft,pad=16,size=13})
        row.label.supportRichText=false; row.label.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
        M.networkRows[i]=row
      end
      M.networkDetailBox=box('NetworkDetailBox',X,282,CW,238,'terminal')
      make_image('NetworkDetailMark',M.networkDetailBox.gameObject.transform,0,1,0,0,CW,2,tint('blue'))
      M.networkDetailText=label('NetworkDetail',X+16,290,CW-32,226,13,'text')
      M.networkDetailText.supportRichText=false; M.networkDetailText.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
      M.networkPath=label('NetworkExportPath',X,498,CW-270,28,13,'muted',A.MiddleLeft)
      M.networkPath.supportRichText=false
      M.networkPath.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
      M.networkPastePath=button('NetworkPasteExportPath',X+CW-262,498,148,28,'粘贴导出目录',function()
        M:SetNetworkExportDirectory(true)
      end,{size=13})
      M.networkDefaultPath=button('NetworkResetExportPath',X+CW-108,498,108,28,'默认目录',function()
        M:SetNetworkExportDirectory(false)
      end,{size=13})
      M.networkClear=button('ClearNetwork',X,532,168,38,'清空记录',function() M:NetworkAction('clear') end,{size=15})
      M.networkHar=button('ExportHar',X+180,532,168,38,'HAR（仅 HTTP）',function() M:NetworkAction('export',{format='har'}) end,{size=15})
      M.networkJson=button('ExportNetworkJson',X+360,532,168,38,'JSON（含 TCP）',function() M:NetworkAction('export',{format='json'}) end,{size=15})
      M.networkBack=button('NetworkBack',X+CW-168,532,168,38,'刷新记录',function()
        M.networkDetailSeq=nil; M.networkDetail=nil; M.nextNetwork=0; M.dirty=true; M.nextRefresh=0
      end,{style='light',size=15})
    end,
    paint=function(show,cfg,selected)
      if show then M:RefreshNetwork() end
      M:PaintNetwork(show)
    end,
  })
end
