package java.nio.channels.spi;

abstract class AbstractInterruptibleChannel implements java.nio.channels.Channel, java.nio.channels.InterruptibleChannel { protected AbstractInterruptibleChannel() {} protected void begin(); void close(); protected void end(boolean a); protected abstract void implCloseChannel(); boolean isOpen(); }
